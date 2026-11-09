# S32 M3t-3 live run

2026-11-08, cycle 1 on `spike/s32-m3t3`, starting HEAD `8e58c9b7`.
V1 ran revision `98c4673e` using the requested sequence: `m3t3_orbdata.py`,
`run.py --prepare-only`, `m3t3_observer.py --public-plan`, then
`run.py --no-build --m3t3-manifest`. Evidence stays in the private
`/Volumes/Dane/orbkit-dev/private/s32/m3t3-V1/` directory. This note records
only harness facts and authored-code findings; no Sony bytes or addresses.

## V1 evidence and causes

All 18 launched native/interpreter legs contain a v1 header followed by a
missing trace-file grep diagnostic. No event rows, aggregates, or END seal
were returned. The first pair is at `xlate-checks.log:1–13` and
`results.log:115–135`; the same pattern repeats for every leg.
All headers use `m3t3-sdt-v1` and match V1's bound source, observer, pin,
fixture inventory, artifact inventory and public-plan identity. The failure
occurs after the artifact checks and before observer readiness / guest release.
It is not evidence of a grammar-version or manifest mismatch, nor of a
native or translated fixture assertion failure.

The startup path in `m3t3/run.sh` exits when READY is absent, without emitting
DTrace stderr from the temporary `err` file. Consequently V1 does not retain
the exact D compiler diagnostic. The generic parser error also conflates a
short, correctly versioned capture with an invalid version.

The generator calls `sprintf` for every event's causal ID. FreeBSD stable/15's
[D identifier table](https://github.com/freebsd/freebsd-src/blob/stable/15/cddl/contrib/opensolaris/lib/libdtrace/common/dt_open.c)
offers `printf`, `lltostr` and `strjoin`, but no `sprintf` D subroutine.
A host compile-only test of the script (macOS D, standard libraries disabled,
constants substituted for macros and the FreeBSD proc argument) rejects the
original with `undefined function name: sprintf`; removing that expression
allows compilation. This establishes a producer defect consistent with V1's
startup failure; the lost V1 stderr prevents claiming its exact diagnostic.

`contracts PARTIAL` lists 632, 633 and 634 because planning registers the
`thread_suspend.c` anchors in m3t3. The standalone `thread_suspend` group was
not selected, and the original-suite legs never passed READY. Additionally,
the harness discarded even a valid native seal's decoded stdout instead of
feeding its named assertions into `Run.image`. Thus this report establishes
unexecuted/uncollected checks, not a K/N regression.

Commit `98c4673e` only moves the owner-exit test's `before` context from an
automatic zero initializer to static BSS. It is filled by `get(&before)` before
comparison and used only in that later fork test. The three named anchors
execute earlier in `spin_read_signal_tests`; the static change cannot explain
their absence here. Kernel behavior still needs a fresh native live run.

## Cycle 1 changes

Event IDs retain their v1 five-component identity, now assembled with
`lltostr` / `strjoin`. Startup failure cancels/reaps the parked owner, stops the
observer, emits a fixed stage marker plus any trace/stderr, and removes its
temporary directory. Readiness polling also stops when the observer exits.
The parser distinguishes a valid header missing its seal from version failure
and reports fixed public-safe producer/startup errors; raw diagnostics remain
in private evidence. All loss, error, identity and cleanup checks stay strict.

Only a validated, complete native `thread_suspend` capture supplies original
suite stdout to the named-check collector. Interpreter output and partial or
failed captures cannot satisfy native contracts. M3t-3 lifecycle acceptance
remains NOT EXERCISED where the gated runtime witnesses are still missing.

## Validation and next run

All **93 focused host tests passed**, including 19 observer tests, fixture and
selection/runner regressions, the production native suspend adapter (22
scenarios), wait-entry admission adapter, translated suspend/checkpoint adapter
(30 scenarios), and kernel lifecycle control/native adapters. These use host
scheduler doubles, not a running kernel. The guest-link test and FreeBSD source
header checks were excluded. The new regressions execute startup failures with
and without partial trace output and the real named-check collector with valid,
partial, failed and wrongly bound native captures while the interpreter stays
valid. No incomplete native capture earns a contract pass.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run \
  test_thread_suspend.ThreadSuspend.test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension \
  test_thread_suspend.ThreadSuspendWaitAdmission \
  test_thread_suspend_xi.ThreadSuspendXi.test_production_translated_entry_checkpoint_and_lifetimes \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters
```

The generated D script passed the host compile-only check for both
`M3_DETAILED=0` and `1`. The check substitutes root PID 100, detail mode and a scalar
for `args[0]->pr_pid`, then invokes `dtrace -e -x nolibs -Z -q -s <temp-script>`.
`-e` enables no probes. It covers D syntax, expressions and format argument
types, not FreeBSD CTF, probe attachment, buffering or kernel execution. macOS
emits SIP/kernel-cache warnings; the adapted compiler check exits 0. An ordinary
host `-C` invocation is unusable here because system D libraries/kernel types
and sandboxed cpp `/dev/fd` access fail before this script is compiled.

Cargo workspace tests passed **175/175**, including 140 runtime tests:

```sh
cd runtime/orbis-xlate
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle1-cargo-target \
  cargo test --offline --locked --workspace
```

The first Cargo attempt failed at `sccache rustc -vV` with `Operation not
permitted`; disabling the wrapper resolved it. Existing upstream libc symbol
signature warnings remain. Shell syntax, generated-file equality and
`git diff --check` passed. Logs are under `/private/tmp/m3t3-cycle1-*`.
No kernel, guest image or runtime artifact build, VM run or commit occurred.
`runtime/orbis-xlate/xlate/src/threads.rs` remains untouched.

## Development loop and expected V2

The merged `run.py dev up` / `dev run --only m3t3` path supports these same
native/interpreter cells. `orbis_dev.prepare_run` builds the selected payloads,
stages required title libraries, calls `m3t3_observer.prepare` with
`--m3t3-public-plan`, exports the payload archive and packs the shared commands.
`run_images` calls the same `guest_checks` and final contract oracles, with
private evidence and sysctl restoration. Results always remain PARTIAL/dev.
It requires an existing bootable image with the matching kernel/module;
`dev run` refreshes userspace payloads, not the kernel. Use `dev reload-kernel`
only with an already built compatible module, or start from a fresh matching
base image when kernel changes require it. No development VM was started here.

The broader dev host suite passed 18 of 19 tests. Its pre-existing failure,
`test_ro_export_and_shared_launcher_machine_override`, expects
`QEMU_MACHINE=pc-q35-11.0`, while the unchanged owner-pinned launcher hardcodes
`pc-q35-11.1`. Thus the dev path cannot currently supply the claimed 11.0
override. Retain the owner-pinned 11.1 policy; resolve that launcher/test mismatch
separately if the intended host needs 11.0. This is independent of the observer
and native-contract fixes.

For the supervisor's next live run, first integrate/review the other worker's
thread-prepare fix; then use a new private `m3t3-V2` directory and the complete
V sequence again. Refresh artifacts and payload/observer binding after the
final source changes; V1's source/bundle manifest is stale for this tree.
Record HEAD plus the uncommitted patch and build provenance. Do not reuse V1's
manifest or a stale image with `--no-image`.

Expected behavior: the observer reaches READY, the guest is released, and each
returned capture has event rows, fixed aggregates and an END seal. If startup
still fails, private logs now retain the actual compiler/provider diagnostic
and the public verdict identifies startup failure. After a fully valid native
original-suite leg, the three named 632/633/634 checks should satisfy contracts
PARTIAL. A real assertion/capture failure remains red. Valid native/interpreter
cells still report NOT EXERCISED for missing gated runtime lifecycle witnesses;
compiled/guard/worker/controlled-driver/public-callback obligations stay red.
Host tests do not establish live K/N behavior or full M3t-3 acceptance.

`bd prime` could not open the shared Dolt database (`openat LOCK: operation not
permitted`); `bd search m3t3` also failed on the shared gate/database locks.
The configured project/global Beads skill files are absent. No issue was
claimed, changed or closed; attach these findings from a writable supervisor
session. No commit, push or Dolt sync is performed.

## Cycle 2: V4 evidence and diagnosis

2026-11-08, starting HEAD `83049cff`, same branch. V4 is the first capture
with working observer startup. Reviewed only the private text evidence in
`/Volumes/Dane/orbkit-dev/private/s32/m3t3-V4/` and authored runtime/kernel
sources; no Sony binaries, bytes, addresses or retail-kernel analysis.

The premise that the native exact fixture exited with code 1 is contradicted
by its retained output. `results.log:135` hex-encodes the authored markers
`features avx`, `exact begin`, two `exact latent-lost` observations,
`exact child-continuation`, `exact parent-continuation`, and **`exact pass`**.
There is no `setup fail` or `exact fail` marker. Its native reaper seal has
`guest=0`, `forced=0`, `cleanup=0`, `descendants=0`, `reaped=1`. The
`death.status=1` rows for PIDs 1155/1217 (`results.log:131,133`) are
`proc:::exit`'s CLD_EXITED classification, not either process's exit code.
The ordinary child exit 23 is checked by the fixture's own wait. Native
latent loss is explicitly calibration, allowed by the `native` argument.
The real native capture failure is tracer 137/watchdog 1, absent END aggregates,
and the resulting invalid JSON `"rows":,`. The resources native seal at
`results.log:225` fails in the same way despite all its fixture assertions
passing. A missing tracer seal must remain a capture failure.

The translated exact leg records registration at monotonic 50.837 seconds
and its first BEGIN at 2468.576 seconds (`results.log:157,159`): a
**2417.739-second gap before the first copying lifecycle**. There is one
image/epoch, one ARM/consume sequence, one native fork, and one created child,
PID 21678 (`results.log:167–179`). Both processes die with classification 2
only afterwards (`:181,183`; OOM diagnostics in `console.log:230–232`). A
large later PID does not establish guest fork recursion: the shell sampler
itself creates processes repeatedly throughout this forty-minute interval.
The captured rows provide no evidence of a child replaying the parent path,
repeated engine rebuilding, or a guest child failing to reach `_exit` after
FINISH; neither side reaches a recorded RELEASED state.

The startup cause is in authored code: interpreter flags 3072 enable
`XI_START_M3_WITNESS`, and `runtime/orbis-xlate/xlate/src/lib.rs` sends native
SIGSTOP after CONFIG and before inventory insertion/first guest execution.
The old M3t-2 runner sends SIGCONT; M3t-3 released only its own `go` gate.
Consequently the runtime remained stopped until teardown. FreeBSD's
[timeout send_sig](https://github.com/freebsd/freebsd-src/blob/stable/15/bin/timeout/timeout.c)
sends SIGCONT after TERM, including to reaper descendants. That explains why
execution and the first copying lifecycle start near the outer 2420-second
bound. The inner 2400-second deadline counted nanosleeps rather than elapsed
time and could overrun its twenty-second outer margin.

The second producer cause is independent: a background shell command inherits
SIGINT ignored, and FreeBSD's
[DTrace installsighands](https://github.com/freebsd/freebsd-src/blob/stable/15/cddl/contrib/opensolaris/cmd/dtrace/dtrace.c)
preserves an inherited SIG_IGN disposition. Sending INT therefore does not
request END/aggregation flush; the harness subsequently KILLs the tracer.
This matches both native seals' tracer 137/watchdog 1 and absent row totals.

Reviewed `lifecycle.rs`, `lifecycle/{transaction,snapshot,adapter}.rs`,
`threads.rs`, K's `sce_xi_lifecycle.c/.h`, and `sce_fork.c`. R calls initialized
libthr fork exactly once after disposal, independently reconstructs either
side, discovers child bootstrap identity, replaces the child context, and
imports only K's FINISH completion. K's completion sets parent RAX=child PID,
RDX=0 and child RAX=0,RDX=1; `sce_fork.c` preserves the native host return
path. Nothing in V4 justifies changing those semantics. The new Cargo test
exercises saved post-SYSCALL RIP, real disposal/rebuild and production context
import on both modeled sides, reaching the authored exit syscall after one
fork and one rebuild. It is not a FreeBSD/libthr/live completion proof.

**The precise allocation responsible for the subsequent OOM is not established.**
V4 lacks usable sampled RSS and the runtime disposal/rebuild REPORT bridge.
Fixing the stopped startup and teardown protocol removes the demonstrated
forty-minute stall and execution during outer TERM cleanup. It does not prove
that post-copy memory use is correct. If a promptly resumed leg still exhausts
memory, retain stage/RSS evidence for that separate failure; do not relabel V4
as a demonstrated fork storm or claim host tests fixed an unseen allocator bug.

## Cycle 2: intended rfork refusals

`console.log:233–237`'s flags are exactly `xlate_fork_resources.c:invalid()`'s
five inputs: 0, RFPROC=0x10, RFMEM=0x20, contradictory copied/empty FD tables
0x1014, and unsupported extra bit0x4010. Native `sys_orbis_rfork` deliberately
returns EINVAL for all five; these diagnostics are expected. The native
resources output at `results.log:225` contains `resources pass`,
`rfork-copy-fds pass`, `rfork-empty-fds pass`, and `rfork-invalid pass`.
This is distinct from valid copying 0x14/0x1010, translated shared-VM ENOSYS
refusals 0x30/0x34/0x1030, and the EBUSY resource leg. No rfork flag policy or
kernel lifecycle behavior was changed.

Each invalid input now has its own named begin/pass/fail assertion, including
its EINVAL result and ECHILD check. The fixture inventory/verdict requires all
five, in addition to the aggregate assertion. Expected kernel warnings cannot
substitute for successful refusal assertions or a complete bound capture.

## Cycle 2: fixes and bounds

M3t-3 now observes the translated root's stopped state after observer READY
and `go`, then sends native SIGCONT to that owned PID. The initial runtime
rendezvous is bounded at 300 polls of 0.1 seconds; early exit retains the failed
leg's own result. Observer shutdown uses TERM and a 20-second KILL watchdog in
both normal and early cleanup paths. Missing row totals produce the named
`observer-seal-missing` error instead of malformed JSON. Lowercase authored
`setup fail`/cell fail markers are rejected explicitly.

The native reaper owns a **180-second CLOCK_MONOTONIC deadline** beginning
before root creation, and polls `PROC_REAP_STATUS` for **at most 32 descendant
processes**, including the root. Exceeding 32 produces `process-limit`; elapsed
time produces `leg-timeout`. Cancellation/monitor failures also have distinct
reasons. Polling nominally sleeps 10 ms; the process cap is a detection/kill
threshold, not synchronous fork admission or a guarantee against transient
overshoot. Native PROC_REAP_KILL kills the owned tree, including stopped or
detached descendants, followed by at most 5 seconds/500 cleanup polls.
Reaping progress no longer bypasses the elapsed-time check, and a root wait
status obtained during cleanup is retained. The seal records the observed
process peak; caps/forced cleanup/residual descendants remain failures.

An outer native `timeout -s KILL 200` bounds a broken owner and its descendant
tree without TERM's implicit CONT. The observer adds at most 20 seconds of
flush grace. The normal stalled-leg path should return at roughly 185 seconds
plus flush, with the owner fallback at 200 seconds plus flush, and the runner
continues with the next leg. Named limit errors survive even if the trace
seal is incomplete. Sampling starts from the actual captured root PID instead
of the timeout wrapper. A host sampler regression also exposed multiline PID
strings passed through `awk -v`: the host BSD awk rejects these as a newline
in a string. PID lists now use one space-separated line, awk failures stop the
sampler, and a missing first sample prevents guest release. The source-bound
v1 seal now also requires `processes`;
reprepare manifests/artifacts together, rather than replaying older v1 seals
against this decoder.

## Cycle 2: validation and next live run

All **100 focused host tests passed**, including the production native reaper
adapter (clock advancement independent of sleep count, process cap, cancel,
monitor error, stubborn descendants, nonzero real status), a real host
SIGSTOP/CONT handshake, a background tracer preserving ignored INT and
flushing on TERM, actual sampler tree sums, sequential continuation after
timeout/process-limit, and
mutation checks for every invalid rfork input, result and missing assertion.
The shell integration uses authored Python process doubles and fixed resource
samples; it does not exercise FreeBSD ps/procctl or DTrace attachment. C units
were syntax-checked and authored assembly parsed without guest linking.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run test_fork_guest \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters
```

Cargo workspace tests passed **178/178** (143 runtime), including the added
parent/child post-fork continuation regression:

```sh
cd runtime/orbis-xlate
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle2-cargo-target \
  cargo test --offline --locked --workspace
```

Rust formatting, shell syntax, observer generated-file equality and
`git diff --check` passed. Logs: `/private/tmp/m3t3-cycle2-host.log` and
`/private/tmp/m3t3-cycle2-cargo.log`. No kernel, guest image or runtime artifact
build, VM, commit, push or Dolt sync was performed. Production runtime/kernel
code and pins remain unchanged; the runtime change is a host regression test.
Beads `prime`/`search` again failed on shared database/gate locks with
`operation not permitted`; no issue was claimed, changed or closed. The
configured local/global Beads skill files are still absent.

For the supervisor's next V run, use a fresh private evidence directory and
reprepare the source/fixture/observer/plumbing identity after the final patch;
rebuild/stage the changed fixture and reaper, and use compatible loaded
kernel/runtime provenance. The runtime/kernel behavior itself is unchanged.
Expected first observations: native exact still emits `exact pass` (possibly
`latent-lost`), DTrace exits 0 with rows/aggregates/END; translated startup gets
CONT promptly and one fork follows without the 40-minute gap. Resources emits
all five named refusal checks; the native unsupported-flags logs are expected.
A stuck/storming leg returns a named failure and zero residual descendants,
and the following leg runs. A valid capture still reports NOT EXERCISED for
the already documented missing lifecycle witnesses. Inspect any remaining
prompt post-copy failure/OOM independently; no live acceptance is claimed.

## Cycle 3: V5 evidence, fixes and remaining uncertainty

2026-11-08, starting HEAD `3c6c92e9`, branch `spike/s32-m3t3`.
Evidence references below are to the private `m3t3-V5` directory. Read only
text logs and authored runtime/kernel sources; no Sony executable, byte dump,
address, or retail kernel was read or copied into this note.

V5 contains **18 CAPTURE headers but only 12 END records** in
`xlate-checks.log`. Four translated resource/peer/exec captures end with
`observer-seal-missing`; native public ends with `ERROR capture`; translated
public has only its header. Thus the premise that every V5 leg has END does
not hold for the retained evidence.

### Resource accounting

For example, `xlate-checks.log:24` records native exact guest/tracer/cleanup
zero, RSS/threads zero, one sample, seven FDs. The same zero RSS/thread pattern
occurs throughout, including 36 samples for native original stress (`:882`).
This is a column-format bug, not evidence of a jail PID namespace failure:
FreeBSD's [ps parsefmt](https://raw.githubusercontent.com/freebsd/freebsd-src/stable/15/bin/ps/keyword.c)
treats the rest of one format argument after `=` as the column header.
`-o pid=,ppid=,rss=,nlwp=` therefore selects only PID. Awk silently converts
the three absent columns to zero, while procstat can still find that PID.

The sampler now supplies four separate `-o` arguments, validates four numeric
columns, counts only observations containing an owned PID, and samples the
root/descendant tree every 100 ms while the native owner runs. Sampler failure
after its first observation also invalidates the capture. The native owner
additionally collects actual `wait4` rusage in normal and forced reaping;
this accounts for short-lived guests missed between polls. Sealed RSS is the
maximum of sampled tree RSS and reaped-process peak RSS; it is an estimate,
not an exact simultaneous tree peak. Threads/FDs remain sampled maxima.

The verdict requires a real sample and a reaped root, and retains strict
status, cleanup, process-cap, loss and identity checks. It no longer imposes
positive minima on RSS, threads or FDs: those are measurements, and a guest
may legitimately close every FD. Missing or malformed sampling still fails.

### Translated OOM, including the no-child EBUSY leg

`console.log:229–231,238–240,245–246,251–253,256–258,280–283` explicitly
records failed-to-reclaim-memory kills of translated guests and/or DTrace.
The missing observer seals on resources/default, resources/busy, peers and
exec correspond to tracer OOM deaths. Exact's real wait status is 9, not an
exit(1): `xlate-checks.log:62` has guest=9, reaped=2, forced=0. Original
translated stress has guest=9, reaped=2, forced=1 (`:929`). These are real
guest/capture failures, not status-classification false positives.

Exact records one child creation and parent REBUILDING/native success, then
both deaths (`:43–49`), with no FINISH or guest continuation. Crucially,
resources/busy records native **EBUSY with child=0** (`:163–164`) before the
same OOM pattern. A child-only reconstruction, replay or wait bug cannot
explain that leg. The source reconstructs an engine even on consumed native
failure, which narrows the common suspect to generation reconstruction.

The engine allocates four approximately 4-GiB metadata bitmaps for a 47-bit
identity view (code/watch/dirty/fetch approval). Its `zeroed_words` relies on
libc calloc preserving sparse commitment. That is not a valid allocator
guarantee after dirty extents have been freed; upstream
[jemalloc arena allocation](https://github.com/jemalloc/jemalloc/blob/dev/src/arena.c)
contains an eager clearing path. V5 lacks allocation stacks/resident pages
and does **not** prove which allocation caused each kill. Dirty-extent reuse
is a source-supported hypothesis, not a demonstrated V5 allocation trace.

The runtime now removes that unsafe dependency: page-aligned Rust allocations
of at least 64 MiB use fresh private anonymous native mappings and unmap on
free. Smaller/overaligned allocations keep the system allocator. Both
allocation entry points and default realloc/deallocation select consistently
by layout. Native XI placement still owns the runtime band. No engine pin,
kernel policy, libthr fork, guest fork result, saved continuation or FINISH
semantics changed. This is a concrete sparsity fix; eliminating V5's OOMs
requires the next live run, and another allocation fault remains possible.

### Public capture and shutdown cleanup

The public wrapper `ipmi_guest.staged_system` sets `-eu`. The sourced M3t-3
function inherited errexit. Its unguarded guest/tracer `wait` could exit before
the seal, and a second failed wait inside EXIT cleanup could abort cleanup
itself. This explains a source-level path to native `ERROR capture`, the
translated header-only result and orphaned observer/sampler processes.
`console.log:291–292` records the jail-stop watchdog. There is no retained
process list identifying the jail survivors, so attributing every survivor
to this path or claiming shutdown is already fixed would exceed the evidence.

`m3_main` now disables errexit within its owned subshell. Failed waits are
collected as statuses; cancellation and the native PROC_REAP_KILL/wait loop
run to completion before cleanup returns. Parent system staging/restoration
keeps its own shell options. A missing observer row seal now emits its fatal
error **and** an END with reaper status, accounting and fixture stdout. It
cannot pass the decoder. The regression runs consecutive failed guest and
tracer waits under `set -eu`, missing tracer totals, and then continuation;
the existing native adapter covers cancellation and orphan reaping. No
jail-wide unowned-process kill was added. Zero residual owned descendants
and shutdown without the 90-second watchdog must still be verified live.

Public native and interpreter also log copying-fork EBUSY with live dmem/pool
reservations (`console.log:269,279`); the interpreter then OOMs. The refusal
matches the current kernel resource gate and must remain real. Lost stdout
prevents deciding whether library startup or the authored public rung made
that fork. A new `public-entry begin` marker distinguishes reaching main;
the repaired seal retains its actual assertions on the next run. Public
startup/resource behavior is **unresolved**, not an established callback bug
and not a reason to relax the memory-ownership gate.

### Independent signal failures remain unresolved

`xlate-checks.log:332` has guest=256, reaped=1, forced=0: a real exit(1).
Decoded authored stdout contains only `pending-mask begin` and `setup fail`.
The capture has no lifecycle BEGIN or child creation (`:313–319`); this is
before the first fork, not child reconstruction/parent resume/exit/wait.
Its original compound setup assertion does not identify whether install,
block, TID lookup/send, or pending-query comparison failed. These stages now
have separate fixed failure markers (TID lookup retains its existing setup
failure). No expected result was weakened.

The original translated stress stdout (`:929`) also has a real failed
signal-handler-after-resume assertion **before** its later lifecycle OOM.
OOM does not explain away that earlier failure. Added fixed diagnostics split
install/create/suspend/send/hold/resume/delivery/retirement while preserving
the original assertion, order and stress counts. The authored K/N signal and
lifecycle adapters were reviewed; these logs do not establish a specific
kernel semantic defect. Kernel sources remain unchanged. Both signal failures
need the finer evidence on the next live run; no signal fix is claimed.

### Validation and next run

All **106 focused host tests** and **180 Cargo workspace tests** passed
(145 runtime). Host tests include FreeBSD C syntax-only/assembly parsing,
the production wait4/reaper adapter, strict resource/identity negatives,
the corrected sampler arguments/tree sums, malformed/single-column ps output,
missing target, and inherited `set -eu` failure/cleanup/seal cases. The source
binding now includes new untracked, nonignored source files as well as tracked
ones; a regression changes an uncommitted runtime source and requires the
hash to change. This binds the new allocator even before staging/commit.

The allocator tests reconstruct and dispose actual full-span metadata three
times, and use host `mincore` to require sparse residency before touching a
fresh/recycled 64-MiB mapping. They also check zero initialization and realloc
in both directions across the allocator boundary. These exercise the actual
runtime allocator in the host test binary, not FreeBSD native placement or a
live post-libthr-fork execution. Existing continuation/parent/child tests pass.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run test_fork_guest \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters \
  test_thread_suspend.ThreadSuspend.test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension \
  test_thread_suspend.ThreadSuspendWaitAdmission \
  test_thread_suspend_xi.ThreadSuspendXi.test_production_translated_entry_checkpoint_and_lifetimes

cd runtime/orbis-xlate
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle3-cargo-target \
  cargo test --offline --locked --workspace
```

Changed Rust file formatting, shell syntax and `git diff --check` pass.
Logs: `/private/tmp/m3t3-cycle3-host.log`,
`/private/tmp/m3t3-cycle3-cargo.log`. No artifact/kernel/image build, VM,
commit, push, Dolt sync, architecture/ADR edit or pin change was performed.
`bd prime`/`bd search m3t3` again failed on shared locks with `operation not
permitted`; project/global Beads skills remain absent. No bead was changed
or closed; attach this handoff from a writable supervisor session.

For V6, refresh the fixture, native owner and runtime artifacts and the entire
source/observer/payload binding together; the private native reaper trailer
now includes wait4 RSS. Use a fresh evidence directory and record the patch
as well as HEAD. No kernel semantic change requires a new kernel for this
patch. Expected native captures have real accounting and no minimum-count
false failures. Expected failed captures retain END/status/stdout and run
cleanup even in public staging. Check promptly whether reconstruction stays
sparse, reaches parent and child FINISH, and emits both continuation markers.
If signals/public remain red, retain the new stage diagnostics rather than
inferring a fork bug from a generic wait status. Verify no owned jail
descendants remain and shutdown avoids the watchdog. The existing gated
lifecycle/worker/guard/public-callback proof gaps still prevent M3t-3 acceptance.

## Cycle 4: V6 diagnosis and REPORT bridge

2026-11-08, starting HEAD `b70d4864`, branch `spike/s32-m3t3`.
Reviewed V6 private text logs and authored sources only. No Sony executable,
byte dump, address, or retail kernel was inspected or added to the repository.
**This cycle does not resolve all eight real failures.** The observer and
exec rendezvous have concrete fixes; exact and signal semantics still need
finer live evidence. The public resource refusal is retained.

### Per-failure findings

| V6 leg | Evidence and cause | Change / remaining requirement |
|---|---|---|
| exact / interpreter | `xlate-checks.log:64`: guest=11, tracer/cleanup/watchdog/forced=0, two reaped processes. `:37–51` shows one copying transaction, one child, and RELEASED on both sides before both native deaths. Stdout stops after exact begin. | This is a real post-FINISH signal-11 failure, not OOM, recursion, timeout, or missing FINISH. Its exact failing instruction/cause is **unresolved**. Detailed captures now retain post-release host callbacks and scalar guest-trap diagnostics; the old ACTIVE-only filter discarded those. No speculative register/FP/base reset was applied. |
| signals / interpreter | `:498`: guest=256, forced=0. Authored stdout is pending-mask begin followed by pending-query fail; `:479–485` has no lifecycle BEGIN or child. | Failure precedes fork. The retained marker does not distinguish syscall error, absent pending bit, additional low bits, or upper words. Added those distinctions and a mask readback before sending. No signal semantics fix is claimed. |
| exec / interpreter | `:941`: guest=1024, forced=1, three owned processes. Native entry passes; translated entry never prints, although its new image registers (`:630`). Oracle subsequently prints entry but fails the compound result. | Every witness exec sent SIGSTOP before its first guest instruction; H resumed only the initial root. The stopped translated child times out its fixture wait and remains visible to later ECHILD assertions, explaining the four failed subcases. Added PREATTACHED test mode: H's native owner gate already waits for observer READY, so this profile skips the runtime attachment stop on **every** new exec. M3t-1/2 retain their original stop behavior. Verify the new translated entry/exit and no forced descendant cleanup live. |
| public / native | `:999`: guest=256, forced=0. Public-entry begin and guest-atfork begin both print. `console.log:257` explicitly refuses copying fork with a live dmem/pool reservation. | Real resource-gate refusal after reaching main. Added a distinct public-resource-busy diagnostic; no foreign allocation/reservation is released and the kernel gate remains unchanged. The copying/allocator rung remains **unexercised** with this startup state. |
| public / interpreter | `:1035`: the same exit(1), entry markers and zero forced cleanup; `console.log:267` has the same resource refusal. | Same resource admission cause. This is not evidence of callback dispatch or broken disposal. No public fork wrapper is invented. |
| peers / native | `:341`: guest/tracer/cleanup/watchdog/forced=0, all three fixture cells pass. Initial exec commit and entry rows are present (`:308–311`). The secondary caller's create row (`:326`) references the old commit rather than the new entry. | Producer causal-edge bug, not a row native FreeBSD never emits and not an image-counter ordering bug. Publish the new entry identity as the edge used by subsequent threads after exec. The parser still rejects captures without that edge. |
| thread_suspend / native | `:1412`: clean seal and thread suspend complete, with the original repetitions and named checks. | Same cross-thread exec-entry edge defect. Fixing the producer permits valid native stdout to reach the existing contract collector; no missing entry rule is weakened. |
| thread_suspend / interpreter | `:1497–1498`: real 180-second leg timeout, guest=9/watchdog=1/forced=1. Earlier stdout independently reports signal delivery-failed. During lifecycle, the second fork's exec child registers (`:1482`) and remains stopped until cleanup. | PREATTACHED fixes the demonstrated exec-child stall without increasing the deadline. The earlier signal-after-resume failure remains **unresolved** and must still fail. Full original wait/debugger/repetition acceptance remains separate. |

The retained signal evidence is insufficient to name a kernel mask/admission
bug. In particular, neither pending-query failure nor delivery-failed proves
that the new sparse allocator or fork reconstruction is at fault. The added
fixed diagnostics and post-release callback/trap capture are follow-up
instrumentation, not claimed fixes for those two failures.

### Runtime witnesses now transported and required

The existing `lifecycle::witness::record` sites now issue synchronous REPORTs
only with `XI_START_M3_WITNESS`; ordinary production execution emits none.
New kinds 27–47 carry scalar stage/generation/slot/detail fields. The gated
kernel adapter adds its current kernel image and lifecycle epoch, including
the actual bootstrap child before FINISH installs its registration. It does
not accept a runtime-provided epoch, mutate lifecycle authority, import state,
or print guest pointers. DTrace uses only kernel SDT/syscall/proc probes.

The bridge carries:

- Actual `Vm::shutdown` workers-joined, jobs-cancelled and outstanding-handles
  results before disposal and ARM. Zero workers is a measured result, not
  proof of exercised background compilation.
- Fieldwise snapshot/source identities, actual lease-return sites, the closed
  snapshot inventory and zero leases, disposal, copy-window freeze/thaw,
  completion/import and parent/child role sites.
- Rebuilt source IDs, equality of restored CPUID overrides, actual CPUID APIC
  projection and sampled logical TSC_AUX, plus precise split stores and AMD
  x87 policy read from every rebuilt VM and vCPU. Extra CPUID/TSC sampling is
  gated out of production.
- Actual owned interruption/fault path classification and chain-link evidence
  before the next run clears it; an exclusive InterpreterBackend additionally
  reports after an actual returned run. Unknown/pre-execution paths cannot
  certify a compiled tier. Owned deferral kinds/counts are reported separately,
  including Unknown-path interruption while a compiler section is deferred.

Review found another observation hazard: a REPORT issued inside a native
callback could pass through generic syscall-return handling and consume the
interrupted guest call's saved entry. Gated witness reports now preserve both
that entry and the dispatcher phase and return only their native control
result. A host regression checks this for all witness kinds, including rejected
reports. This repair makes observation inert; V6 does not demonstrate that it
caused either unresolved signal failure.

Host validation also exposed a fast-tracer cleanup race: cancellation could
reach the flush helper before its trap owned the sleeper, leaving capture
pipes open for twenty seconds. A readiness handshake now precedes helper
cancellation. The real-shell regression repeats this fast completion case;
this is a source/test finding, not a demonstrated cause of V6's failures.

The decoder requires snapshot/lease/shutdown/disposal evidence before every
observed ARM and independent source/policy/config restoration before parent
and child FINISH. Missing rows now fail a requirement; the old blanket
"sites lack a gated REPORT bridge" excuse is removed. Causal edges and native
process birth/image identities remain mandatory. Authored begin/pass write
markers bind executed-path records to individual cells; marker text or a
profile flag alone earns no execution evidence. Detailed lifecycle peer
reports bind through the existing kernel admission/ACK edges. Execution rows
are bounded per thread/path/cell or lifecycle epoch, avoiding an unbounded
per-instruction trace during original stress.

The former **165** placeholder cells now consult bound captures. **150**
automatic cells (30 fixture cells times block/chain/region/helper/background)
are launched through the same native-owner runner. The other **15** belong
to the three controlled fault/phase cases and still require their external
driver. Region and background are explicit test configurations; compile-hold
validation now accepts the real kernel-supplied RET_IRET bit. A background
cell requires actual compiled execution and a positive causal shutdown worker
join inside its markers; this still does not establish that an optimized
worker product executed or that queued/inflight/completed product races were
driven. Those obligations remain NOT EXERCISED. Background flags or compilation
alone cannot satisfy the check. Original thread_suspend stays native/interpreter
only and keeps its full loops and 180-second bound.

No live cells are newly credited by this host-only cycle. Remaining NOT
EXERCISED obligations include actual compiler-section/worker-product phase
coverage where absent from a cell, host libthr/jemalloc atfork proof, parent632
continuity and terminal phase coverage, full-suite causal wait/debugger/
repetition evidence, the real timed fault/phase driver, and public callback
dispatch without a public title fork wrapper. The public copying rung also
needs a startup/allocator state eligible under the existing resource gate.

### Validation and handoff

The focused suite passes **115 host tests**, including production kernel
routing/lifecycle adapters under sanitizers, unchanged suspend adapters,
FreeBSD kernel/header syntax-only checks, authored C syntax/assembly parsing,
real shell failure/cleanup continuation, and new bridge/causal/path negatives.
The runtime's existing repeated parent/secondary-child reconstruction test
now captures actual witness calls and checks shutdown/disposal/rebuild order,
restored IDs and all policy/CPUID/AUX report bits. **180 Cargo workspace tests**
pass, including 145 runtime tests.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run test_fork_guest \
  test_xi_decode \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters \
  test_thread_suspend.ThreadSuspend.test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension \
  test_thread_suspend.ThreadSuspendWaitAdmission \
  test_thread_suspend_xi.ThreadSuspendXi.test_production_translated_entry_checkpoint_and_lifetimes \
  test_xi_signal.XiSignal.test_native_header_syntax

RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle4-cargo-target \
  cargo test --offline --locked --workspace --manifest-path runtime/orbis-xlate/Cargo.toml
```

The generated D passes host compile-only checks for detail0/1, with `-e`
(no enabled probes), root/detail constants and the FreeBSD proc argument
substituted, system D libraries disabled, and a host `user_addr_t` typedef.
This checks syntax/types, not FreeBSD CTF/attachment or live buffering. Initial
host compilation without that missing system typedef failed before compiling
the marker probe. Expected macOS SIP/kernel-cache warnings remain. Changed
Rust formatting, generated D equality, shell syntax and diff whitespace pass.
Logs are `/private/tmp/m3t3-cycle4-{host,cargo,report-purity}.log`.

For the next supervisor live run, refresh kernel/module, runtime and fixtures
and regenerate **all** source/observer/artifact bindings together in a fresh
private evidence directory. This cycle changes the kernel REPORT adapter and
start-flag validation; a V6 kernel/module cannot supply that bridge. Expect
new exec entries without an attachment stop and native cross-thread entries
with the correct edge. Check exact's first post-FINISH host/trap records and
signals' new mask/query distinctions before attributing a cause. Confirm the
original signal handler independently of the repaired exec timeout. Missing
runtime witnesses, absent tier paths and resource-refused public copying must
remain red.

No artifact/kernel/image build, VM, commit, push, Dolt sync, pin/upstream edit,
or architecture/ADR edit occurred. Beads remained unavailable: `bd prime` and
`bd search 'M3t-3'` failed on the shared Dolt/gate locks with operation not
permitted. Project/global Beads skill files were absent. No bead was changed
or closed; the supervisor must attach this handoff from a writable session.

## Cycle 5: V7 leases, bootstrap masks and controlled exec

2026-11-08, starting HEAD `690311b4`, branch `spike/s32-m3t3`.
Reviewed private V7 text evidence and authored/public sources only. No Sony
executable, bytes, addresses or retail kernel were read or copied into this
note. No production artifact/kernel/image build, VM, commit, push, Dolt sync,
pin/upstream edit or architecture/ADR edit occurred.

### Saved leases: a decoder defect

V7 `xlate-checks.log:494–495` contains the resources caller's snapshot and
following lease-release REPORT, for the same runtime generation and slot,
with logical **source ID zero**. Its next copying transactions repeat this
at `:534–535` and `:574–575`. END `:636` has guest, tracer, cleanup, watchdog
and forced all zero. The parser's combined "missing saved lease release"
predicate wrongly required a positive source ID. The engine allocates source
zero first; runtime slot, registration and lifecycle identities are separate.
The restoration check made the same erroneous assumption.

The ledger R release point already exists in `Access::with`: save the complete
CPU, drop the leased VM Arc, return CPU/resources and continuation to the
inventory, decrement leases, then return to the engine-free dispatcher. Only
afterwards can `begin_call`/the real forwarder, CHECKPOINT, copying BEGIN or
terminal exec sleep. Disposal requires closed admission, zero leases/prepares,
drained tokens and exclusive VM ownership. Its repeated snapshot/release rows
attest that retained inventory; they are not the first release point. No
production lease lifetime was changed.

The decoder accepts zero source IDs while requiring causal release order,
matching slot/runtime generation and equality across restore, plus all prior
owner/shutdown/FINISH checks. Negative tests reject missing release, wrong
slot/generation and changed restored source. A Cargo test verifies source zero,
the actual save/release report order, zero leases before ACTIVE_CALL and no
sleeping-stack VM Arc. Replaying V7's 63 captures now validates **43**; **20**
still fail on actual guest status. This removes the demonstrated cause of the
129 duplicated cell errors; it is decoder replay, not new live acceptance.

### Bootstrap signal masks and exact's fault

All six translated signals legs stop at **pending-mask-check fail**, before
sending the signal or invoking fork (`xlate-checks.log:4040–4197`, interpreter
END `:4062`, exit1). Native signals passes all five cells. The failure is
earlier than pending-queue inheritance or rebuild.

The native XI mask adapter treated `xi_ctx == 0` as an internal compiler
thread. However, `orbis_exec_setregs` installs the initial guest's thread
record **before** runtime entry, and REGISTER_PROCESS installs its context
later. FreeBSD libthr's `_thr_signal_block`/unblock uses native BLOCK/SETMASK.
During this bootstrap interval the old adapter applied BLOCK and ignored the
matching restore, leaving the guest mask strengthened. The same wrong test
covered copying-child guest records before fresh registration.

The kernel adapter now identifies internal threads by absence of a guest
**record**. The production C regression executes the bootstrap BLOCK/restore
pair with a record but no context, checks the unchanged guest mask, then
checks that a true internal worker can still block and cannot unblock.
Substituting the original classification makes this regression fail. Guest
sigprocmask/pending handling and native signal bookkeeping remain authoritative.

Exact's interpreter trace establishes **both** sides rebuilt (`:71–72`) and
reached RELEASED (`:73–74`) before **both** raised read page faults,
form5/detail1/SIGSEGV (`:77–78`). END `:93` has guest signal11 and zero
tracer/cleanup/watchdog/forced. Other translated tiers fail similarly. The
authored setup initializes GS only through its initial signal handler; the
post-fork probe reads FS then GS after saving registers/FP. The bootstrap mask
defect explains an unset GS base copied and faithfully rebuilt on both sides,
then a read fault at the GS load. A Cargo regression rebuilds real vCPUs:
both loads succeed with initialized bases; with GS unset, FS succeeds and
the authored GS load raises a read fault. Exact now requires its setup handler
to have run before fork, preventing setup failure from masquerading as reset
damage.

**Evidence limit:** V7's fault rows omit guest PC, fault address and bases.
The GS attribution is a source-supported diagnosis with host reproduction,
not a directly captured V7 fault-PC/register measurement. A fresh run must
confirm it. No speculative fork-result, register, snapshot or FP reset was
made. The original translated suspend leg also has delivery-failed and later
exits70 after an owner/duplicate-suspend assertion (END `:16104`). The mask
fix addresses its delivery precondition; the later owner failure remains
independently unverified and must not be credited as fixed.

### Public admission and missing tier captures

Public native reaches main/fork, then exits1 with `public-fork-error` and
`guest-atfork fail` (`xlate-checks.log:9138`); no child is created and cleanup
is clean. The matching kernel diagnostic is the existing copying-fork refusal
for a live dmem/pool reservation (`console.log:334`; interpreter repeats it
at `:344`). All public tiers retain this startup restriction. The library
stub's result does not take the fixture's raw `-EBUSY` diagnostic branch;
it does not contradict the kernel refusal. No library-owned reservation is
released or gate weakened. An eligible public startup/allocator configuration
is still required. This is not repaired by engine disposal.

The parser now separates actual guest wait status from tracer, cleanup,
watchdog, descendant and forced-cleanup failures; exit1/signal11 no longer
share a generic "cleanup failure" label.

Two formerly external cases now use existing APIs. The authored fixture stops
its captured root before the attempt. A native controller waits for that
owned PID to stop, changes the translator, and sends CONT only on successful
configuration. PREATTACHED prevents a startup stop from aliasing this gate.
Missing-translator clears the configured vnode; postcommit selects the
already authored invalid text artifact, whose exact content is verified
before launch. Both keep an explicit translated destination. The former must
return precommit ENOEXEC to a usable old image; the latter must produce native
SIGABRT/wait/reap without an old-context completion. Existing EXIT cleanup
restores configuration even after controller failure.

Both cases now launch for interpreter and all five compiled tiers. **10 of
15** missing compiled-tier captures have a driver; this supplies attempts,
not guaranteed executed-path acceptance. The remaining five child-rebuild
cells need a real runtime injection hook; no existing enabled hook was found.

### Compiler phases, validation and next run

`test_support_hold_compile` delays synchronous vCPU materialization before
the backend callback. Its entered bit does not identify background queue,
in-flight or completed products. Enabling it cannot discharge the 29 live
compiler-product obligations. Existing APIs can force these phases in a host
harness: `pause_compiler` plus a real successful submission keeps work queued;
a compiled-code-observer rendezvous holds a real in-flight worker;
`wait_idle` without draining retains the completed product. A new Cargo test
drives all three through production `Process::dispose` and the pinned adapter,
checking actual cancellation, worker join and zero outstanding handles.

**The live per-cell compiler-phase driver/REPORT binding remains missing.**
The host harness is not installed in the runtime. Worker callbacks lack a
registered guest XI context, so their existing REPORTs cannot prove a
coordinator's lifecycle phase. A live implementation must retain and bind
worker-phase observations to that generation/request and release coordination
guards before copying. The 29 obligations remain NOT EXERCISED; no flag or
warmup timing is credited as phase coverage.

Validation: **119 host tests** and **183 Cargo workspace tests** (148 runtime)
pass. Coverage includes production transport/lifecycle/suspend adapters,
FreeBSD header syntax, authored C syntax/assembly parsing, native controller
success/error/early-exit cases, source/release mutation negatives, segmented
continuation and actual compiler-product disposal. Changed Rust formatting,
shell syntax and whitespace checks pass. Logs are
`/private/tmp/m3t3-cycle5-{host,cargo,mask-mutation}.log`.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run test_fork_guest \
  test_xi_decode \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters \
  test_thread_suspend.ThreadSuspend.test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension \
  test_thread_suspend.ThreadSuspendWaitAdmission \
  test_thread_suspend_xi.ThreadSuspendXi.test_production_translated_entry_checkpoint_and_lifetimes \
  test_xi_signal.XiSignal.test_production_transport \
  test_xi_signal.XiSignal.test_native_header_syntax

RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle5-cargo-target \
  cargo test --offline --locked --workspace --manifest-path runtime/orbis-xlate/Cargo.toml
```

The first Cargo attempt caught a private test-helper call; the regression now
checks the public Exit and saved RIP directly. No production visibility was
widened. Beads `prime`/`search 'M3t-3'` still fail on shared Dolt/gate locks
with operation not permitted; project/global skill files remain absent.
No bead was claimed, changed or closed; attach this handoff from a writable
supervisor session.

For V8, refresh kernel/module (mask classification changed), exact/exec
fixtures and all observer/runner bindings together in a new private directory.
Production runtime semantics are unchanged. Expect zero-source lease and
restoration evidence to validate, exact's setup handler then both
continuations, signals to advance beyond mask readback, and the controlled
exec attempts without forced cleanup. Retain the full original suspend suite;
inspect its delivery and later owner assertion separately. Public refusal,
missing actual tier/guard/worker proof, compiler-phase coverage and uninjected
child failure remain red. Complete M3t-3 acceptance is not claimed.

## Cycle 6: V8 compiler products and remaining failures

2026-11-08, starting HEAD `041a5432`, branch `spike/s32-m3t3`.
Reviewed the private V8 text captures, END records, authored stage output and
console diagnostics. No Sony executable, bytes, addresses or retail kernel
were read or copied into this note or the implementation. No production
artifact/kernel/image build, VM, commit, push, Dolt sync, pin/upstream edit or
architecture/ADR edit occurred.

### Evidence inventory and a correction to the requested failure list

The supplied directory has **75 captures**. Its `run.log` contains **28**
`M3t-3 FAIL` checks: 12 guest-status256, 11 trace-grammar, four
guest-status17920 and one old-context rejection. Several checks reuse the
same failed capture; these are not 28 independent executions. No additional
real failure appears in that log. The reported total 29 and translated
default-exec exit1/exit70 failures are not present in these V8 files.

All seven default `xlate_fork_exec` legs have guest/tracer/cleanup/watchdog/
forced zero and passing fixture assertions (`xlate-checks.log` END lines
5536, 6338, 7101, 7864, 8627, 9390 and 10153). Their native, translated and
oracle destinations enter and their repetition cells pass. Exact and signals
also have no guest failures here. This does not supply missing execution,
deferral or compiler-product evidence, and does not justify changing exec's
register/completion semantics in response to an absent failure.

### Live compiler-product driver

`m3_compile::Driver` is installed only with the existing valid
M3_WITNESS+COMPILE_HOLD test profile. `Vm::test_support_hold_compile(100ms)`
remains configured on each generation, including reconstructed generations,
for actual synchronous materialization/interruption/deferral observations.
**That API holds a synchronous vCPU before its backend callback. It cannot
hold a background worker.** Its entered bit is never reported as a worker
phase or used to infer cancellation or compiled execution.

The live driver instead uses the pinned backend's existing observer and
queue coordination APIs. It wraps the generation's actual JitBackend,
including the region backend; it creates no second compiler backend and
never publishes its diagnostic products into the guest cache. Its input is
an authored self-jump IR with noncanonical symbolic PCs, which cannot alias
guest executable units. No guest memory, Sony code or guest address is an
input to those products or their REPORT.

The first real foreground materialization or background submission starts
the internal, signal-masked worker with a drained preflight job. This must
happen while native thread creation is admitted: trying to spawn the worker
after K has frozen a copying transaction would correctly fail EBUSY. A cold
backend earns no phase credit and teardown does not start a worker for it.
After reconstruction the new backend repeats that preparation during real
dispatch, after FINISH; child bootstrap still has its required single thread.

At the retiring-generation disposal cut, after all vCPUs, leases and producer
handles are gone, the driver:

1. Waits for ordinary work to finish, submits a real authored product and
   waits idle without draining it. Its compilation observer independently
   confirms that compilation succeeded; the product remains completed.
2. Submits another product and holds the worker inside its real compiled-code
   observer, before the completion is returned to the done queue. A bounded
   condition-variable rendezvous establishes the in-flight state.
3. Pauses dequeueing and submits the third job behind that held worker. The
   existing pause guard leaves the popped job in flight and keeps the third
   job queued, even if the observer returns before shutdown acquires its lock.
4. Emits scalar runtime stage22 on the registered coordinator with all three
   phase bits. It releases the observer, invokes the actual consuming backend
   shutdown, and drops the weak coordination guard before copying. The actual
   shutdown must cancel exactly one job, join exactly one worker and report
   zero outstanding handles. Vm's subsequent Drop is idempotent and never
   starts the driver twice.

This is the compiler-product race at the **fork transaction's disposal cut**,
not proof of products at guest syscall entry. At the actual native libthr
fork, every product and worker must already be disposed by design. The driver
does not hold a worker across native fork, and must not be described as doing
so. It also does not certify an optimized worker product executing as guest
code, or a notification landing inside the worker's compiler critical section.

The blanket compiler-phase producer gap is removed. Each compiled cell with
an observed copying ARM now **requires** one phase rendezvous in that cell,
bound to the same PID/birth/image and kernel image/lifecycle epoch, preceding
the actual shutdown reports and ARM. Worker/cancellation/handle reports must
share one positive runtime generation and have counts 1/1/0. Missing,
duplicate, wrong-epoch, partial-bitmask, wrong-count and wrong-generation
evidence fails. A stage flag or warmup alone earns nothing. Each original
owned tier/interruption and compiler-deferral requirement remains; a guard
now specifically requires Compile and a positive owned deferral count.

The exclusive **InterpreterBackend cannot force any of the three product
phases**: it has no compiler, queue, worker, tier-up submission or completion
API. Its three phases remain explicitly NOT EXERCISED, with that reason.
Native oracle legs have no runtime compiler. Refused/returning operations
without a copying disposal/ARM retain the missing-boundary gap. No live phase
coverage is credited by these host tests. If acceptance specifically requires
products already held at guest syscall entry, that stronger boundary remains
NOT EXERCISED; this disposal driver does not establish it.

### Remaining causes and fixes

| V8 failure | Evidence and cause | Change / limit |
|---|---|---|
| Postcommit exec, six capture legs and five repeated cell checks | All END records are clean and the authored postcommit assertion passes. Each capture contains `imgact_sce: translator: file size outside ELF header to 128 MiB bounds`. The mapper uses uprintf, which writes to the controlling terminal independently of the child's redirected stdout and contaminates the strict result channel. | The precise translator format-refusal diagnostic goes to the kernel log. No filtering, diagnostic allowlist, grammar relaxation or exit-status masking was added. Unknown tracer diagnostics still fail. |
| Original `thread_suspend` interpreter, old-context rejection | END 16170 is clean; the full original suite, including all stress loops, says complete. The first rejected row is 12071: a peer's retained-inventory stage18 before terminal exec. The peer reports at 12069–12081 have no causal edge to the coordinator's exec commit 12084. Timestamps agree with the native teardown but cannot supply a causal edge. | Gated M3 REPORT probes now serialize under PROC_LOCK, as the existing lifecycle and runtime-report bridge do. The generated observer chains those serialized report/state identities and consumes the final ledger head at exec, then clears it for the new image. The strict old-context rule remains. A synthetic cross-thread regression passes only with the explicit edge, even with reversed capture order. |
| Background `xlate_fork_peers`, plus blocked-read/held632/secondary checks sharing that capture | END 4034 has guest17920 and clean cleanup, with stop kind 4. Both blocked-read and held632 have already passed. At 4012 the parent has rebuilt two slots, including the secondary caller; the child later rebuilds and reaches FINISH. The parent stops before FINISH. The recorded reason 4 is only the exit class; the old observer discarded its diagnostic detail and the rate-limited console has no matching EXIT detail. | Source review found a concrete race: REBOUND, WAIT and FINISH can collide with another member's staged copyout and receive uncommitted EBUSY. The runtime treated that as fatal. Those specific operations now yield/retry EBUSY with the original input descriptor restored. BEGIN/ACK/ARM keep their existing policies; ESTALE, EFAULT and protocol errors remain errors. This is a tested source defect and a plausible V8 cause, **not a proven attribution** from the available stop record. New stage23 carries control operation, command and errno; stop records retain only recognized scalar protocol tags, never PC/address details. V9 must confirm the failure is gone or identify the remaining substage. |
| Public, all seven legs and five repeated cell checks | END11044/11100/11154/11208/11262/11316/11370 have guest256 and clean cleanup. All reach main, registration/thread/allocation activity and `public-fork-error`; the console reports the same live dmem/pool reservation refusal as V7. No copying child is made. | The existing resource gate is authoritative. No library reservation was released, gate weakened, callback dispatch invented or pass credited. An eligible public startup/allocator setup remains required. The evidence does not identify a library-owned reservation that this fixture can safely release. |

The reported default exec exits therefore have no V8 root cause to fix.
Blocked-read and held632 are not independent V8 assertion failures; their
shared capture is rejected because secondary later stops. Public failure and
the exact cause of that parent stop remain unresolved live requirements.

### Validation and next run

**121 host tests** pass, covering the production kernel routing/lifecycle
adapters under sanitizers, REPORT purity through the new last kind 49, retained
suspend adapters, FreeBSD header/source syntax, authored fixture syntax and
assembly, native ownership/controller cleanup, compiler-phase binding
negatives and causal exec negatives. **186 Cargo workspace tests** pass,
including 151 runtime tests. The new tests execute the actual profile wrapper
through Process disposal for block, region and background; verify real
cancel/join/zero-owner results; prove that worker creation happens before a
simulated freeze and never during teardown; and check contention retry and
error preservation. Existing synchronous hold tests still check owned Compile/
Publish deferrals and subsequent clearing independently of phase bitmasks.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run test_fork_guest \
  test_xi_decode \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters \
  test_thread_suspend.ThreadSuspend.test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension \
  test_thread_suspend.ThreadSuspendWaitAdmission \
  test_thread_suspend_xi.ThreadSuspendXi.test_production_translated_entry_checkpoint_and_lifetimes \
  test_xi_signal.XiSignal.test_production_transport \
  test_xi_signal.XiSignal.test_native_header_syntax

RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle6-cargo-target \
  cargo test --offline --locked --workspace --manifest-path runtime/orbis-xlate/Cargo.toml
```

Generated D matches its generator. Host D compile-only checks pass with
detail0/1, `-e` (no enabled probes), system libraries disabled, substituted
root/detail/proc arguments and a host user_addr_t typedef. The first `-C`
attempt failed because the sandbox prevents the preprocessor opening its
output at /dev/fd; explicit constant substitution avoids that host restriction.
This checks D syntax/types, not FreeBSD attachment or buffering. Expected
macOS SIP/kernel-cache warnings remain. Changed Rust formatting, shell syntax
and diff whitespace pass. Logs are `/private/tmp/m3t3-cycle6-{host,cargo,dtrace}.log`.
Cargo caught the missing standalone smoke module and the consuming-shutdown/
Drop double invocation while developing the driver; both are corrected.

For V9, refresh kernel/module, runtime and the entire observer/source/artifact
binding together in a new private evidence directory. Expect stage22 before
shutdown 11/12/13 and ARM in every exercised compiled copying transaction,
with 1/1/0 results; missing evidence stays a failed requirement. Keep actual
owned execution and Compile deferral checks separate. Expect postcommit
diagnostics only in console/kernel logs and the original interpreter suite's
peer reports causally before exec. Check the background secondary parent's
FINISH first; if it stops, inspect stage23 and the scalar protocol reason.
Re-run every original stress loop with the existing 180-second bound. Public
resource refusal and the stronger syscall-entry phase boundary must remain
red until independently exercised. No complete M3t-3 acceptance is claimed.

Beads `prime`/`search 'M3t-3'` cannot open the shared Dolt/gate locks
(operation not permitted); project/global Beads skill files are absent.
No bead was claimed, changed or closed. Attach this handoff from the
supervisor's writable session. All changes remain uncommitted.

## Cycle 7: narrowed core, dedicated held632 proof, and V9 triage

2026-11-08, starting HEAD `e4367360`, branch `spike/s32-m3t3`.
Applied the owner's narrowed acceptance decision. Reviewed only private V9 text
captures and scalar diagnostics; no Sony executable, bytes, addresses,
disassembly or retail kernel were read or copied into the checkout. No
production build, VM, commit, push, remote sync, pin/upstream edit or
architecture/ADR edit occurred. Host test compilation and Cargo tests only.

### Acceptance split

The registry now distinguishes `ALL_TIERS` from `REQUIRED_TIERS`/`CORE_TIERS`.
`requirements(cell, tier)` is the acceptance policy used by both the artifact
manifest and the live runner/verdict.

| Required M3t-3 core | Scope |
|---|---|
| Authored fork/exec/exit/wait/signals semantics | `xlate_fork_exact`, `xlate_fork_resources`, `xlate_fork_peers`, `xlate_fork_signals`, `xlate_fork_exec`, on native, interpreter and block |
| Existing raw argument legs | Resources default/busy/refusals; exec default/unselected/missing-translator/postcommit. The four translated-only semantics retain their existing native inapplicability |
| Additional compiler/host proof | **`xlate_fork_peers`, `held632/block` only**: queued/in-flight/completed products, actual linked host atfork path plus allocator/thread renewal, original parent632 ownership/snapshot through fork and one completion/import after633 |

This is **26 automatic capture legs**, covering **89 required semantic cells**:
27 native, 31 interpreter, 31 block. The dedicated held632 cell adds the three
extra obligations above. Its blocked reader and running peer make this fixture
more suitable than the single-thread exact fixture for the combined proof.

The following are visibly **DEFERRED M3t-3b**: every chain/region/helper/background
cell; compiler-phase, host-atfork and additional632 proof on other cells;
`xlate_fork_public`/guest-atfork and public callback dispatch; all original
`thread_suspend` obligations, including fork/exec/debugger and original stress
coverage; and the external timed fault/child-rebuild-failure driver. The
original suite and its assertions/repetitions remain intact in source.
Deferred cells are emitted into the terminal and `checks.txt` in a separate
collection. They never enter passed/failed counts, acquire contract passes,
launch guest legs or create a missing-input SKIP. They do not block the core.
The existing generic `--only` exit5/partial-run convention remains unchanged.

The selected core also no longer requires title-library staging through
`needs_title`/`OP_TITLE_REQUIRED`. Prepared core artifact identities exclude the
public and original-suite artifacts. Manifest metadata includes per-cell required
proof and explicit deferred tier/proof scope. The historical full matrix stays
available as inventory, without advertising its tiers as required acceptance.

### What V9 actually failed

The 12 status256 check failures are seven public-fixture captures plus five
per-cell checks reusing those captures. Their authored output reports
`public-fork-error`/`guest-atfork fail`, consistent with the live reservation
refusal already investigated in cycle6. The single status512 capture is the
original interpreter `thread_suspend` suite: its debugger-pending632 **exec**
assertion fails; exit and native-kill cases pass, as does the later owner suite.
These failures belong to the deferred work. No native/interpreter/block core
capture has a nonzero guest wait status. No guest register, wait status, signal
or kernel resource semantics were changed to hide these failures. Required
cells still reject status256, status512, assertion failure, incomplete capture,
trace loss, stale identities, cleanup failure and runtime protocol stops.

For orientation only, replaying the old V9 text against the new policy yields
16 clean native/interpreter core legs, nine block legs missing owned execution
path evidence, and the dedicated block leg missing product phases. These are
old, differently bound captures, **not acceptance of the changed source**. In
particular the narrowed scope does not turn missing compiled execution into a
PASS or a deferred cell.

### Phase driver cause and fix

The live runner used block flags **17408**, without `XI_START_M3_COMPILE_HOLD`
(**8192**). `Driver::install` requires WITNESS plus COMPILE_HOLD, so the compiled
profiles never installed the cycle6 driver. V9 exact/block has no stage22 and
its actual worker/cancellation/handle shutdown counts are 0/0/0. This is a
profile-selection defect, rather than evidence that an emitted phase witness
was lost during shutdown binding.

The dedicated peers/block leg now uses **25600**. Its reconstructed generations
inherit that same profile. The existing driver still produces real authored
compiler jobs in the retiring backend, after leases/producers disappear and
before disposal/ARM. The dedicated verdict requires exactly one stage22 with
all three bits, followed by same-epoch, same-positive-generation shutdown
reports with cancellation/join/handle counts 1/1/0. Missing, duplicate, partial,
wrong-count and wrong-generation evidence remains a core failure. Phase
requirements on all other cells are explicitly deferred; exclusive interpreter
execution no longer receives an impossible compiler requirement.

As in cycle6, this is proof at the fork transaction's **retiring-generation
disposal cut**. Products cannot survive to the real native fork. It does not
claim that products were already present at guest syscall entry, nor that a
worker product executed as guest code. Owned tier execution remains a separate
strict requirement.

### Dedicated host-atfork and632 witnesses

With the explicit hold/witness profile only, the runtime registers native
`pthread_atfork` prepare/parent/child callbacks before BEGIN. Each callback
performs a real native malloc/write/read/free round trip. The existing linked
libthr `fork()` remains the only copying call. After it returns, scalar
stage24 records the observed prepare and appropriate side counts, each exactly
one. The callbacks contain the native allocator round trip and atomic counters;
REPORT runs after fork returns, outside signal/recovery context. The callbacks
exercise the wrapper and allocator; they do not replace or instrument the
internal libthr/jemalloc hooks.

After actual FINISH, before reopening runtime guest dispatch, each side creates
and joins a new masked native thread with native allocator activity and repeats
allocation on the caller. Only successful activity emits stage25. Parent
observations bind to the parent's ARM epoch; child observations bind through
the actual CHILD_BOOTSTRAP constructor and native creation edge to the child's
**fresh kernel image identity**, rather than reusing the parent's identity.
Both callback and renewal evidence are mandatory, with FINISH ordered before
renewal. The gated REPORT range now ends at51 (BASE26 + stage25); observation
purity is still checked for the entire range.

Successful syscall633 now has an explicit scalar suspend-resume probe under
PROC_LOCK. The dedicated observer requires identical original request/owner/
target/registration and all1280 frozen634 bytes before/after ARM, then the
original633 release and exactly one original reader completion/import after
that release. The serialized resume edge joins the runtime report ledger.
Stages4/5 and25 may retain an existing released epoch; they never create an
epoch or gain lifecycle authority. D captures completion rows only for a
resumed retained target, clearing that selection at import, to avoid expanding
every unrelated post-fork syscall into two trace rows. Fixture assertions still
check the real byte, held completion and subsequent peer progress.

### Validation and next run

**123 host tests** pass, including required/deferred registry and manifest
selection, real shell profile selection, positive and negative dedicated
captures with fresh child identity, absent/wrong phase and atfork evidence,
632 snapshot mutations, status256/512, production kernel REPORT purity through
kind51, released-epoch observation gating, retained suspend adapters,
FreeBSD fixture syntax/assembly and native reaper cleanup. **187 Cargo tests**
pass (152 runtime). The new isolated host subprocess really forks, exercises
native allocator callbacks and creates/joins a fresh host thread on each side;
this validates the implementation on the host, not FreeBSD live acceptance.
Existing driver tests still execute actual block/region/background backend
products and consuming shutdown with 1/1/0 counts and no worker spawn at freeze.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run test_fork_guest \
  test_xi_decode \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters \
  test_thread_suspend.ThreadSuspend.test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension \
  test_thread_suspend.ThreadSuspendWaitAdmission \
  test_thread_suspend_xi.ThreadSuspendXi.test_production_translated_entry_checkpoint_and_lifetimes \
  test_xi_signal.XiSignal.test_production_transport \
  test_xi_signal.XiSignal.test_native_header_syntax

RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle7-cargo-target \
  cargo test --offline --locked --workspace --manifest-path runtime/orbis-xlate/Cargo.toml
```

Generated D matches its generator and passes host compile-only checks for
both detail modes with `-e -x nolibs -Z -q`, substituted root/detail/proc values
and a host user_addr_t typedef. No probes are enabled by `-e`; this checks
syntax/types rather than FreeBSD attachment or buffering. Expected macOS
SIP/kernel-cache warnings remain. Rust formatting, shell syntax and diff
whitespace pass. Logs are `/private/tmp/m3t3-cycle7-{host,cargo,dtrace}.log`.

The supervisor's next private run must refresh kernel/module (new resume probe,
REPORT range and released-epoch observation), runtime, generated observer,
runner and manifest/source/artifact bindings together. No public plan or
original full suite is necessary for this core run. Expect exactly26 capture
legs; explicit DEFERRED M3t-3b output for the moved matrix; dedicated stage22
before shutdown and ARM with 1/1/0; both stage24 sides and post-FINISH stage25;
and retained632/633/read completion continuity. **Do not expect a complete core
PASS solely from this change:** V9's missing owned block-execution witnesses
are still required, and any still-unobserved block cell must remain NOT
EXERCISED. Their separate observation gap has not been replaced by profile
flags, compilation counts or guest markers. No live M3t-3 acceptance is claimed.

Beads `prime`/`search M3t-3` still fail opening the shared Dolt/gate locks
(operation not permitted); local/global Beads skill files are absent. No bead
was claimed, changed or closed. The supervisor must attach this handoff and
the deferred inventory to M3t-3/M3t-3b from a writable session. All changes
remain uncommitted.

## Cycle 8: held-read completion gate and pending syscall-exit paths

2026-11-08, starting HEAD `e820c563`, branch `spike/s32-m3t3`.
Reviewed only V10 text captures/scalar diagnostics in the private
`/Volumes/Dane/orbkit-dev/private/s32/m3t3-V10/` directory and authored
sources. No Sony executable, disassembly or retail kernel was read. No Sony
bytes or addresses were copied into the checkout. No kernel/image/runtime artifact build,
VM, commit, push, Dolt sync, upstream/pin change or architecture/ADR edit occurred.
Host test compilation and Cargo tests only. The owner's V10 result remains
75 PASS, two held632 failures and 38 missing-block-path checks; this cycle is
not a new live acceptance run.

### Held632 cause and fix

V10's peers/block held632 window is `results.log:2781–2927`. It contains
five byte-identical frozen634 observations, ARM at2859, both rebuilds and
FINISH, renewed host activity, and the original633 release at2925. There are
**zero reader completion/import rows**, and no rows at all from that target.
The authored fixture nevertheless passes: it checks the frozen snapshot,
that guest reader continuation remains stopped before633, and the byte/result
after633. These facts do not establish that runtime import waited for633.

The source defect is the order after `forward()` in `run::dispatch_owned`:
R called `complete_call()`, serviced lifecycle work, imported K's completion,
then reached the next execution checkpoint through `drain()`. M3t-2's kernel
final leave marks the original entry ready and leaves the real kernel wait
undisturbed; the retained632 request is enforced when R calls CTL8. Therefore
a real read returning while held could be marked/imported before633 even
though the subsequent checkpoint prevented guest continuation. The observer
selected stages4/5 only **after**633, hiding the early pair and yielding the
generic missing/early/duplicate error. The capture's missing rows alone cannot
time the import; the production ordering and regression establish this defect.

R now calls a **completion checkpoint before marking or importing** any
returning guest call. It passes the process-owned K mailbox directly to CTL8,
without publishing the old vCPU over the sole completion. CTL8 accepts that
CONTEXT or CONTEXT|RESTART observation in SYSCALL/ASYNC state, normalizes only
its local copy and never overwrites the mailbox or an already frozen634.
Ordinary execution publications retain their ASYNC/ret0/zero-aux contract.
Committed417 metadata, thread-prepare metadata, restart state and AMD latent
FP state survive the new gate. Thread exit retains its nonreturning handling.

EINTR services the lifecycle engine-free and retries the same completion gate.
Parent disposal/rebuild can occur while632 remains owned, with no engine lease
on the sleeping stack and no syscall replay. Only a successful gate permits
CompletionReady and the one import. The kernel's real read continuation may
finish; runtime completion/import and guest execution wait for633. The runtime
protocol description and CTL8 header comment now state that distinction.

The observer selects the retained target from **admission**, preserving early
completion/import evidence instead of hiding it until resume. It still clears
selection after import. Dedicated acceptance requires one stage4 then one
stage5 after the original633, with identical image/epoch/generation/slot and a
preceding rebuild of that generation. Missing, early, duplicated or mismatched
completion evidence remains FAIL. No assertion, wait status, snapshot check,
resource gate or lifecycle authority was weakened.

### Prepared syscall-exit binding

The explicit Cargo feature is **`x86jit-syscall-exit-evidence`**, checked by
`HAS_SYSCALL_EXIT_EVIDENCE`. It is disabled by default and unavailable at
unchanged pin5a04b74. The sole upstream adapter, `syscall_path`, reserves the
integration contract `Vcpu::syscall_exit_evidence()` with `path()` and `rip()`.
These names are a proposed adapter target, **not an available or compiled
upstream API**. Reconcile them with the final accessor, verify that RIP is the
saved post-SYSCALL RIP and that evidence belongs only to the current run, then
enable the feature after the authorized upstream/pin integration. The runtime
builder exposes the explicit opt-in `XLATE_X86JIT_SYSCALL_EXIT_EVIDENCE=1`.
Enabling it against today's pin fails compilation rather than supplying a
fallback. The enabled branch cannot yet be tested with the installed upstream.

Immediately after validating each actual SYSCALL exit for2/251/59/7, before
fork BEGIN, exec or wait forwarding, the runtime uses the existing gated
M3t-3 REPORT channel. Existing stage10 RUN_RETURN records guest number and
saved RIP. Only the upstream accessor can supply a tagged stage19 EXECUTED
row immediately before it, with the path kind, same call number and same RIP.
The adapter accepts Interpreter, CompiledBlock with a site/nonzero host PC,
or Region with a site/nonzero host PC and entry. No compiler counts, profile
flags, guest markers, PC lookup or interruption/fault elsewhere invent a
syscall path. There is no new REPORT number or XI structure layout.

The decoder binds every observed fork/exec/wait boundary in a block cell,
including its created descendants, to the immediately preceding runtime path
on the same dispatcher and K image/epoch. Every lifecycle admission must have
its own preceding copying/exec boundary. Reused, missing, interpreter, wrong
call, wrong RIP, wrong epoch or unrelated path evidence cannot satisfy block
coverage. The D producer never deduplicates tagged syscall paths, even when
the guest repeats a wait at the same RIP, and leaves legacy path deduplication
independent. Stage10 is observational before BEGIN and grants no authority.
With the feature off, it has **no qualifying path**, so block cells remain
NOT EXERCISED. Other real failures still take precedence over missing coverage.

### Validation and handoff

**126 host tests pass** and **189 Cargo workspace tests pass** (154 runtime).
The new runtime regression executes the production dispatch and actual pinned
engine disposal/rebuild: one read, unimported completion through CTL8 EINTR,
rebuild while held, modeled633, and one stage4/import pair in the rebuilt
generation. The production kernel suspend adapter's31 cases include the intact
completion mailbox and original634 through lifecycle attention/retry, plus
restart/committed-signal observation and malformed-return rejection. Existing
signal,417, restart, thread-creation, atfork, resource and shutdown tests pass.
Synthetic decoder tests cover early/duplicate/missing/wrong-continuation
completions, each syscall binding mismatch, repeated calls, and explicit
NOT EXERCISED when only an unrelated owned block path exists. These are host
proofs, not FreeBSD scheduling, native-fork or live acceptance measurements.

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t3_observer test_m3t3_fixtures test_selection test_run test_fork_guest \
  test_xi_decode \
  test_xi_lifecycle.XiLifecycle.test_child_guest_inheritance_without_host_state \
  test_xi_lifecycle.XiLifecycle.test_production_control_and_native_adapters \
  test_thread_suspend.ThreadSuspend.test_actual_adapter_state_lifetime_errors_snapshot_signals_and_passive_syscall_suspension \
  test_thread_suspend.ThreadSuspendWaitAdmission \
  test_thread_suspend_xi.ThreadSuspendXi.test_production_translated_entry_checkpoint_and_lifetimes \
  test_xi_signal.XiSignal.test_production_transport \
  test_xi_signal.XiSignal.test_native_header_syntax

RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m3t3-cycle8-cargo-target \
  cargo test --offline --locked --workspace --manifest-path runtime/orbis-xlate/Cargo.toml
```

Generated D matches its generator and passes host compile-only checks for
detail0/1 with `-e -x nolibs -Z -q`, substituted root/detail/proc values and a
host user_addr_t typedef. No probes are enabled. This checks D syntax/types,
not FreeBSD attachment, buffering or scheduling. Expected macOS DTrace warnings
and existing upstream libc-signature/unused-mut Cargo warnings remain. Changed
Rust formatting, shell syntax and diff whitespace checks pass. Logs are
`/private/tmp/m3t3-cycle8-{host,cargo,dtrace}.log`.

The supervisor's next live run needs refreshed kernel/module, runtime,
observer and all source/artifact bindings together. Keep the accessor feature
disabled until the real upstream API is integrated. Expect the held reader's
stage4/5 only after633 in the rebuilt parent generation; confirm this in fresh
private evidence. Block coverage must remain red until the real accessor
produces each bound path. Do not reinterpret V10 as acceptance of these edits.

Beads `prime`/`search M3t-3` cannot open the shared Dolt/gate locks (operation
not permitted); project/global Beads skill files are absent. No bead was
claimed, changed or closed. Attach this handoff from the supervisor's writable
session. All changes remain uncommitted.

**Cycle 8 review fix (2026-11-08):** The pre-import CTL8 gate now emits
REPORT17 with an explicit completion kind (c=1), observing K's mailbox intact;
execution publications retain c=0 and their strict ASYNC/ret0/zero-aux checks.
The M3t-2 producer resets and correlates both boundary transactions. Its decoder
binds completion attempts to the returning entry/epoch, preserves the mailbox
across EINTR retries, and still rejects missing, stale or replayed returns,
unreleased holds and execution before success. Completion readiness supplies
no execution-path coverage; M3t-2/M3t-3 FAIL conditions remain enforced.
Synthetic regressions cover the extra ordinary-call return, unmatched execution
return, held completion, retries and missing block evidence. All104 host tests
pass via `python3 -m unittest` in `tests/orbis` (Python3.14; both observer and
fixture suites, XI decoder and translated suspend adapters), and all154 runtime
Cargo tests pass with the environment from `build.sh`, offline and locked.
Logs: `/private/tmp/m3t3-cycle8-review-{host,cargo}.log`. No kernel/image build,
VM, x86jit change or commit occurred; the shared Beads lock remains inaccessible.

**Cycle 8 second review fix (2026-11-08):** Translated committed417 imports
now reject pending checkpoint transactions and EINTR retry gaps. Each commit
is bound to its original417 entry and permits exactly one import only after
that entry's successful completion CTL8; another call's completed gate cannot
authorize it. Both requested ordering mutations reproduced acceptance before
the fix and now FAIL. Valid direct/retry imports, missing or unrelated gates,
duplicate imports and existing byte/ownership checks are covered without
weakening existing FAIL conditions. All80 tests pass with Python3.14.7 via
`python3 -m unittest test_m3t2_observer test_m3t3_observer` in `tests/orbis`;
log: `/private/tmp/m3t3-cycle8-second-review-host.log`. No kernel/image build,
VM, x86jit change or commit occurred. Beads remains inaccessible because the
shared Dolt/gate locks return operation not permitted.

## Cycle 8 M3t-2 regression

2026-11-08, branch `spike/s32-m3t3-c8f`, starting HEAD `e2e91f05`.
Read-only offline comparison of the owner's Mac TCG captures:

- Cycle 8, runtime pin `5a04b74`: private
  `/Volumes/Dane/orbkit-dev/private/s32/m3t3-M2R1/xlate-checks.log`.
- Before cycle 8, run `20261107-210329`, pin `b65b969`: private
  `/Volumes/Dane/orbkit-dev/private/s32/m3t2-baseline-20261107-210329/`,
  both `xlate-checks.log` and `orbis.log`.

Each replay starts at `M3T2-CAPTURE` after the leg's raw-capture marker and ends
at its own `M3T2-END`; later harness text is excluded. The initial comparison
used 21 complete captures in each file. The adversarial-review replay below
includes 22 Cycle 8 captures and 21 baseline captures: Cycle 8's newly completed
`xlate_suspend_exact_public/block` ends at line 1239884. The run is still in
progress; missing later legs are not passes or failures. Line anchors
below refer to these private logs. `verdict()` returns false even for valid
core evidence because full original-suite acceptance remains blocked by M3t-3.

### Returning-call readiness

Cycle 8 intentionally adds a CTL8 checkpoint before marking or importing K's
returned mailbox. A request admitted there can stop outside the engine with no
engine interruption. This is a valid suspension point: removing it would
restore the held632 completion/import ordering defect described above. The
M3t-2 decoder's blanket interpreter interruption requirement did not account
for this new readiness path. No runtime change is warranted for that stop.

The wait/interpreter capture at 747915–749808 has five accepted requests:

| Request | Readiness | Evidence and disposition |
|---|---|---|
| 1 | Original GUEST read3 entry | Interpreter entry readiness needs no engine interruption. |
| 2 | Original GUEST sigsuspend341 entry | Same entry rule. |
| 3 | Returning433, REPORT17 kind1, accepted CTL8 | Owned ASYNC notification and normal return, no engine interruption; now validated as completion readiness. |
| 4 | Ordinary REPORT17 kind0 after committed417, notification during runtime drain | The readiness chain validates, but there is no owned engine interruption. Existing U7 authored-execution requirement still fails. |
| 5 | Ordinary execution checkpoint | Owned Interpreter interruption, RIP at `sf_handler_loop`; this alone cannot repair earlier requests or their cell labels. |

The decoder records completion readiness only after checking the same target
and dispatcher, original entry, matching leave, registration epoch, REPORT17
completion boundary, accepted CTL8 observation and frozen snapshot. Architectural
GPR/RIP/selector/FP fields must match the actual returned mailbox; repeated full634
copies still equal the frozen 1280 bytes. Notifications require the owned ASYNC
host token and its normal return before CTL8 acceptance, including when the
notification arrives between REPORT17 and CTL8. Without a notification, any old
return must causally precede admission in the same epoch. CTL8 must subsequently
return successfully after the matching original633 release; EINTR requires a
fresh successful retry with the same entry and unchanged mailbox. Every accepted
request retains its release obligation across all EINTR retries, including an
idle req0 retry. The matching cancellation must causally precede eventual success;
timestamps and merged row order cannot establish that edge. Completion release
also requires its matching original633 call and successful result around that
cancellation. Teardown cancellation, even rc85, cannot discharge it. The633
result may follow the target's CTL8 return; the cancellation must precede that
return. These checks cover accepted completion gates even when readiness came
from the original entry. An earlier completed call cannot authorize another
call's gate or committed417 import.

This alternative discharges only **interpreter wait-fixture readiness**, including
accepted precondition retries and the public alias. It invents no engine path,
compiled-tier execution, compile deferral or engine latency. Exact/REP/compile
interpreter fixtures retain their authored interruption requirement. Compiled
wait tiers retain their actual execution-path requirement even for entry or
completion readiness. Existing hold, transaction, snapshot and417 FAILs remain.

Consequently the full interpreter capture remains NOT EXERCISED, now at request4
rather than request3. Baseline wait/interpreter at 532002–533534 already has
runtime-drain readiness after calls432 and417 (requests3 and4), with normal host
returns after the retained engine exit. U5 accepted that chain without a separate
owned interruption. U7 added authored interruption coverage before cycle 8;
request4's remaining failure is not newly introduced by the completion gate.
Block and region wait captures at 749814–752737 and 752743–755669 fail already
on entry readiness, before any completion stop. Baseline wait/block also lacks
executed-block evidence. Completion mailboxes cannot fill those gaps.

All five new interpreter admissions carry `masked-read`, although stdout names
all three wait cells and the last path names `sf_handler_loop`. Native wait has
the same cell-label limitation. Labels are not execution proof; no capture,
cell ID or authored-unit set was repaired to obtain acceptance.

### Compile region and compile deferral

The baseline has **no `xlate_suspend_compile` capture** and no exercised
compile-deferral leg; its public result explicitly reports compile deferral as
NOT EXERCISED. It therefore cannot establish when either new compile failure
first occurred.

| Cycle 8 capture | Finding | Classification/action |
|---|---|---|
| Region 756286–756619 | Ordinary execution boundary with a Region path and RIP at `sf_compile_cold`; the metadata entry, unit and containing published range entry fall outside the allowed authored entry set. | Pre-existing U7 coverage requirement, currently unsatisfied. Keep `interruption differs from authored execution unit/tier`. Historical occurrence is unproven; no cycle 8 defect is demonstrated. |
| Compile-deferral 756625–757002 | Ordinary execution boundary, compile-hold profile enabled, owned interruption reports `deferred=0, kinds=0, count=0`. | Pre-existing U6 overlap requirement, currently NOT EXERCISED. Profile flags and checkpoint counts cannot replace `deferred=yes kind=compile`. Historical occurrence is unproven. |

The compiler fixture, forced-region adapter, authored execution validator and
M3t-2 profile are unchanged by cycle 8. As a diagnostic only, remove the idle
completion-boundary/return pairs and resequence their causal IDs before running
the pre-cycle-8 `e820c563` decoder. Compile interpreter and block still have
valid core evidence; region and compile-deferral yield the same respective
failures (38/36/40/40 removed records). This shows that cycle 8 did not introduce
the decoder requirements. It does **not** recreate a historical execution:
additional gates can change scheduling and the chance of compile overlap.
Conservatively classify these as existing evidence obligations/coverage gaps,
not proven cycle 8 runtime regressions. No runtime, compiler, upstream x86jit or
entry-set change is justified; a controlled pre/post run with this fixture
would be needed to establish a scheduling regression.

### Drops before and after; proposals only

Counts below describe the initial 21-leg snapshot in each run and sum the numeric
`drops on CPU` diagnostics in its complete exact captures. Received rows and time
spans exclude harness extras; spans use the
minimum/maximum received DTrace monotonic timestamps. Text MiB/s measures
formatted trace output, not kernel principal-buffer consumption. Received
rates are lower bounds when evidence is lost; dropped DTrace records are not
assumed to correspond one-for-one to complete output rows. Native exact legs
in both runs have zero drops/errors.

| Run / exact image / tier | Received rows | Span, seconds | Rows/s | Text MiB/s | Reported drops |
|---|---:|---:|---:|---:|---:|
| Baseline / raw / interpreter | 190549 | 34.127 | 5583 | 5.706 | 0 |
| Cycle 8 / raw / interpreter | 229307 | 36.450 | 6291 | 6.427 | 0 |
| Baseline / raw / block | 110483 | 13.666 | 8085 | 8.123 | 304900 |
| Cycle 8 / raw / block | 152229 | 19.247 | 7909 | 7.969 | 404897 |
| Cycle 8 / raw / region | 144780 | 18.708 | 7739 | 7.798 | 437878 |
| Cycle 8 / raw / chain | 145808 | 19.098 | 7635 | 7.679 | 432004 |
| Baseline / public / interpreter | 196261 | 34.348 | 5714 | 5.863 | 0 |
| Cycle 8 / public / interpreter | 236887 | 42.121 | 5624 | 5.778 | 0 |
| Baseline / public / block | 130131 | 75.302 | 1728 | 1.753 | 257126 |

Raw block increases by 99997 reported drops, **32.8%**, with 39 baseline versus
54 new per-CPU drop diagnostics. Cycle 8 block additionally has one
`syscall:orbis:write:entry` predicate **out-of-scratch-space error**. Region and
chain have 53 and 55 drop diagnostics; no baseline counterpart was run. The new
public/block capture was not yet present in that snapshot; the later complete
capture also fails drops/errors, as recorded in the replay below. Snapshot totals
across available legs are
562026 baseline and 1274779 new drops, but different tier coverage makes their
ratio unsuitable as a regression metric. All other complete legs have no
DTrace diagnostic errors/drops; baseline original/block instead fails trace
seal/count loss without a reported drop diagnostic.

Cycle 8 adds a full 1024-byte completion REPORT17 and its CTL8 return per
returning GUEST call, including idle gates. Explicitly linked received pairs
contribute 32646 rows/36.472 text MiB in raw interpreter, 20295/22.676 in block,
19150/21.409 in region and 19252/21.529 in chain. These are 896/1054/1024/1008
extra rows per observed second, or 16.60%/15.38%/15.24%/15.21% relative to the
remaining received rows. Odd counts reflect missing pairs, not reconstructed
records. Raw interpreter's received rows grow by 20.3% across the two runs;
not all that growth is the new gate. Pins, witness formats and schedules also
differ, so the drop increase cannot be attributed solely to cycle 8.

**Proposed experiments, not applied:** compare the existing authored-leg
2 MiB/CPU, 100 Hz configuration with 4 MiB/CPU and/or 1000 Hz draining, changing
one setting at a time. Reuse original/interpreter's existing manual-resize and
saved/restored `kern.dtrace.bufsize_max` handling; record guest/tracer RSS,
free pages, event-time spans, received bytes and drop classes on identical
complete fixture runs. On eight CPUs, double principal buffers rise from 32
to 64 MiB, excluding other allocations. A larger buffer can merely delay a slow
consumer and cannot by itself cure predicate scratch exhaustion.

Separately measure scratch consumption of the write-marker predicates, which
currently call `copyinstr` with global `strsize=256`. If that is confirmed as
the scratch source, test a marker-length-bounded copy including the terminator,
retaining exact marker equality and all causal rows. No probe filtering is
proposed without that measurement. In particular, suppressing idle completion
boundaries would remove evidence that rejects stale gates and early417 import.
Every drop, error and missing seal must remain fatal. No buffer or probe edit
was made in this task.

### Full offline replay and validation

Replay all 43 complete captures through both HEAD's decoder and the proposed
decoder, without deleting diagnostics, inserting symbols, or changing any
capture bytes: **all 43 verdict strings are identical**, including their boolean
results (false because full acceptance remains blocked). This includes all 22
Cycle 8 and 21 baseline captures after their own raw-capture markers. Thus all
15 previously core-valid legs remain valid (13 Cycle 8, 2 baseline); 28 fail,
and there are no newly valid legs. The
completion fix has a real witness for request3 but does not disguise request4's
failure. The additional public/block leg fails DTrace drops/errors under both
decoders.

| Run / image | Complete tiers | Result under both HEAD and proposed decoder |
|---|---|---|
| Cycle 8 / exact | native, interpreter, block, region, chain | Native/interpreter core valid, 2000 requests each; other three fail drops/errors. |
| Cycle 8 / REP | native, interpreter, block, region, helper | All core valid, 30 requests each, with owned interruption paths in translated legs. |
| Cycle 8 / wait | native, interpreter, block, region | Native core valid, 3 requests; other three fail missing owned interruption execution. |
| Cycle 8 / compile | native, interpreter, block, region, compile-deferral | First three core valid, 1 request each; region unit mismatch; deferral missing compile overlap. |
| Cycle 8 / exact public | native, interpreter, block | Native/interpreter core valid, 2000 requests each; block 1035938–1239884 fails drops/errors. Later legs absent. |
| Baseline / exact, REP, wait, and all three public aliases | native, interpreter, block for each image | 16 missing-authored-symbol FAILs; exact/raw and exact/public block fail drops/errors. |
| Baseline / original `thread_suspend` | native, interpreter, block | Native/interpreter core valid, 65 detailed and 2453 stress requests each; block fails trace seal/count loss. |

The old captures lack U7's symbol/path evidence. Their rejection by today's
decoder already occurs at HEAD; this change does not introduce it. For a
historical comparison, replay the unchanged baseline using the U5 decoder at
`3d3eade0`: **all 21 results match `orbis.log` verbatim**, including 14 core-valid
legs and 7 failures (two exact drop legs, four missing-block-witness legs, one
original seal loss). This comparison must not be described as 14 valid captures
under today's stricter contract. The new REP/block leg advances from historical
NOT EXERCISED with real owned path evidence for all 30 requests; the proposed
change does not supply that evidence. Historically valid wait/interpreter
remains the explicit U7 coverage gap described above, and later public/original
legs are unavailable. Full cross-pin baseline acceptance is therefore **not
claimed**; restoring it by relaxing U7 or fabricating missing symbols is excluded.

All 106 host tests pass: M3t-2/M3t-3 observer and fixture suites. The two added
P1 regression tests first failed against the uncorrected diff (12 failing
subcases), then passed after the fixes. They reject accepted EINTR followed by
one or two idle retries with no causal release edge, a release occurring after
success, missing original633 call/result pairs with cancel85 retained, and
unsuccessful633 results. Positive controls allow a release edge on an earlier
EINTR or the final idle retry, and a successful633 result observed after CTL8
returns. Both wait aliases are covered. The compiled-tier scope loop sets wait
symbols and cell before testing both aliases across block, region, chain and
helper. A separate in-memory mutant moving `not completion_wait` outside the
interpreter condition is killed by all eight alias/tier cases. No decoder file
was changed for that mutation check. Completion mutations cover stale calls,
wrong epochs, missing chain/return/release edges,
wrong readiness kind, frozen/mailbox state mismatches, bad envelope, notification
ownership/token/reason, unsuccessful or changed retries, notification during
the gate, public wait, and shuffled cross-CPU delivery. Completion-only evidence
still cannot cover compiled tiers, compile deferral, exact/REP/compile interpreter
fixtures or an ordinary execution checkpoint. Existing417 ordering tests pass.

Earlier validation recorded all 154 `runtime/orbis-xlate/xlate` Cargo tests
passing with build.sh's environment, the existing pinned `5a04b74` dependency
link and a fresh external target. This is historical validation; the adversarial
review follow-up ran only Python host tests and offline replays, with no builds
or VMs. The commands for those respective validations are:

```sh
PYTHONPATH=tests/orbis python3 -m unittest \
  test_m3t2_observer test_m3t3_observer test_m3t2_fixtures test_m3t3_fixtures

RUSTC_WRAPPER= CARGO_BUILD_JOBS=4 RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 \
  XLATE_X86JIT_COMMIT=5a04b74d3c7e798b5c3d4bc00a28093eaf6fe5df \
  XLATE_SIGNAL_SAFE_EXIT_CONFIRMED=5a04b74d3c7e798b5c3d4bc00a28093eaf6fe5df \
  CARGO_TARGET_DIR=/private/tmp/c8-m2-final-cargo-target \
  cargo test --offline --locked --manifest-path runtime/orbis-xlate/xlate/Cargo.toml
```

Private host artifacts: `/private/tmp/c8-m2-final-observers.log`,
`/private/tmp/c8-m2-final-cargo.log`,
`/private/tmp/c8-m2-final-replay.{py,jsonl}`,
`/private/tmp/c8-m2-baseline-u5.{py,jsonl}`,
`/private/tmp/c8-m2-wait-compare.{py,jsonl}`,
`/private/tmp/c8-m2-final-details.jsonl` and
`/private/tmp/c8-m2-final-counterfactual.log` (the latter produced with
`/private/tmp/c8-m2-counterfactual.py`). The replay summary includes every leg's
line bounds, both verdicts, counts, durations and diagnostics. A second replay
against the final decoder is saved at
`/private/tmp/c8-m2-final-verified-replay.jsonl`; all 42 summaries exactly match
the first replay. All successful
host commands exited 0. Upstream libc-signature/unused-mut warnings remain.
`git diff --check` passes. No commit, push, kernel/image build, VM, protected-tree
write, upstream x86jit edit, buffer change or probe change occurred. Only authored
names and scalar counts are quoted; raw captures remain outside the repository.

For the adversarial-review follow-up, scratch replay summaries, test output and
the in-memory mutation check used `tmp-tests/` in this worktree, removed after
validation. The final 106-test run used the default temporary directory, which
the sandbox permits. A forced worktree `TMPDIR` attempt hit the existing M3t-3
`private destination under repository` guard; no test or guard was relaxed.
The 43-capture replay above supersedes the earlier 42-capture summaries.

Beads prime/search/create cannot open the shared Dolt/gate locks (`operation
not permitted`); the configured project/global Beads skill files are absent.
No bead was created, claimed, changed, closed or synced. The supervisor can
attach this handoff from a session with access to that store.

### Completion-readiness path withdrawn

2026-11-08. The completion-readiness acceptance path described above was
withdrawn from the M3t-2 decoder before merge. Two adversarial review rounds
found acceptance gaps. The first round found an EINTR retry that lost the
633-release obligation, readiness without the original 633 operation, and
compiled-tier scope tests that did not catch a mutant. The second round, after
those fixes, found stale completion evidence that survived intervening target
execution, and a frozen completion state that need not match the same call's
committed 417 import. The path changed no verdict on the 43 saved captures:
the wait/interpreter leg stays NOT EXERCISED at request 4 either way. Keeping
the stricter decoder costs no coverage today. A suspend request admitted at the
completion CTL8 checkpoint therefore remains NOT EXERCISED ("no owned
interruption execution witness"); it is never accepted. The analysis in this
section stands. The evidence design for completion-checkpoint suspension is
follow-up work with the four review findings as its acceptance tests.

## Compile-deferral timeout

2026-11-08, offline diagnosis at `d36be975`, Cycle 8 kernel/runtime,
pin `5a04b74`, Mac TCG. **Harness budget exhaustion during public startup**,
with no evidence of a suspend/compile deadlock. In private M2R1
`xlate-checks.log:1851952–1855805`, PID 4914 has just one observed thread,
TID 100238: 3841 contiguous events over 297.019 seconds, including 2577
`compiled-unit` reports and 126 completed entry/leave transactions. There
is no 632 call, admission, notification, readiness, cancellation or checkpoint
with a nonzero request. Stdout is empty, so the authored fixture's `begin`
marker has not appeared and its target/peer are not observed yet.

The final thread events are leave #3830, completion-boundary #3831,
successful idle checkpoint returns through #3836 (`req=0`), then five more
compiled units, #3837–3841, about 0.11 seconds apart. The thread is making
foreground materialization progress through the timeout, rather than parked
on an outstanding suspend request. Every recorded suspend `held`/`release`
field is zero; these fields describe suspension, not the compile test hold.
`m3_witness::configure_compile_hold` in
`runtime/orbis-xlate/xlate/src/m3_witness.rs` configures a bounded 100 ms
delay. Successive compiled products and engine reentries demonstrate that
earlier holds returned. There is no dedicated compile-hold release event to
identify the last hold's exact phase, and no external release is owed here.

`results.log` repeats the same event stream and `M3T2-END 124 0 0`;
`run.log` reports guest status 124. `console.log` contains startup appinfo
activity for PID 4914, not a later suspend transaction. The killer is
`m3t2/run.sh`'s inner `timeout -k 2 300`, not `budget(image)`'s 2400-second
public observer budget. `ipmi_guest.staged_system` only stages/restores
`/system`; the translated public startup is the expensive part. The successful
public/block comparison reports 22294 compiled units in 63.531 seconds;
the held leg's median inter-product interval is 0.1134 seconds, suggesting
roughly 2500 seconds for comparable work, beyond both previous budgets.

The raw comparison (`xlate-checks.log:756623–757004`) finishes in 9.493 seconds.
Owner TID 100195 admits request 10193 for target 100269, successfully reads
context twice, and releases it with 633/cancel #146; the target's checkpoint
return #60 and later engine entry reference that release. Peer 100270 also
progresses. Its interruption has `deferred=0 kinds=0 count=0`, so completion
correctly remains NOT EXERCISED for compile deferral.

The narrow correction passes a 3600-second guest timeout only for
`xlate_suspend_compile_public/compile-deferral` and raises that image's outer
budget to 4800 seconds for startup/trace collection/cleanup. Other guest legs
retain 300 seconds. Timeout verdicts and witness requirements stay strict.
This is an evidence-based allowance, not a claim that the public leg now
finishes or exercises deferral; that requires a later authorized live run.
No runtime/kernel fix is indicated by this capture.

Validation: 57 focused Python observer/wrapper tests pass; the staged 42-leg
plan carries guest/outer/host limits of 3600/4800/4920 seconds for this leg,
with every other guest limit still 300. Both logs' 3841-event streams match
and have contiguous ordinals. Shell syntax and `git diff --check` pass.
No builds, VMs or commits. Beads ready/create remain unavailable because the
shared gate/Dolt locks return `operation not permitted`; no bead was changed.

Decision (2026-11-08, owner "Simplify" policy for M3t evidence): the one-hour
budget proposed above was not applied. The public compile-deferral leg is
reported as NOT EXERCISED without running it, because the raw
`xlate_suspend_compile` image covers the same cell and an hour of TCG time for
a cell that is NOT EXERCISED in the raw leg buys no evidence.

## Pin e0be30d and syscall-exit witness

2026-11-08, host integration on `spike/s32-m3t3` from `d093b853`.
Pin **e0be30d79db52b52a7b6c631512ac705d5e7c827** replaces `5a04b74` in
`X86JIT_COMMIT`, the literal signal-safety confirmation, builder defaults and
current supervisor commands. The lifecycle adapter and its tests now name the
new pin. `tools/pins` contains no x86jit pin and needs no change. Historical
measurements retain their original pins.

The complete upstream range `5a04b74..e0be30d` contains only `e0be30d`.
Review of all seven changed files confirms that `ExitRequest::request_exit`,
its retained handle, native 64-bit atomic requirement and single Release RMW
are unchanged. The async-signal-safe contract still excludes cloning/dropping
inside a handler. Shutdown, worker ownership and source-ID APIs are unchanged;
interruption accessors and chain-link semantics are retained. Therefore X1's
confirmation is renewed for this exact pin; the existing pin-equality gate
remains intact. The upstream checkout was read only and remains clean.

This supersedes Cycle 8's **Prepared syscall-exit binding**. The real accessor
is `Vcpu::syscall_evidence()`, returning owned `ExecutionEvidence` for the
Syscall just returned; entering any next run clears it, including unwinding.
Its RIP identifies the SYSCALL instruction, whereas the vCPU and stage10
RUN_RETURN carry the resume RIP. The guessed accessor and opt-in Cargo feature
are removed; the adapter is unconditional. Stage19 EXECUTED precedes stage10
for calls 2/251/59/7 only when owned evidence and the full byte span validate:
`instruction_rip < saved_rip`, length 2–15, only legacy prefixes followed by
one SYSCALL. Unreadable spans, REX, INT, SYSENTER, extra instructions and
incorrect lengths emit no qualifying path. The observer checks that bounded
RIP relation with the same immediate dispatcher/image/epoch/call binding.

Compiled evidence uses a function-entry code-map key, whose exact transfer
site can legitimately be absent. The prepared `site: Some` requirement rejected
real block exits. The adapter instead requires a nonzero registered compiled
PC and equality between its optional site and the code map's exact lookup;
regions also require their nonzero owned entry. Only the upstream descriptor
selects the path; code-map presence or profile flags cannot invent it.
Syscalls carry no chain-link flag and these rows require none. Interruption
chain checks remain unchanged. Missing witness stays NOT EXERCISED and every
existing FAIL condition remains enforced.

Validation: **100 Python observer/fixture tests** and **156 runtime Cargo tests
pass**. Real engine tests cover interpreter/block/forced-region syscall loops,
legacy prefixes, repeated wait exits and clearing on the next run. Production
dispatch tests use precise split stores and confirm distinct instruction/resume
RIPs. Negative tests reject invalid spans, missing code-map identity and stale,
wrong-call/thread/image/epoch or equal-RIP observer bindings.

```sh
# In tests/orbis, with installed Python 3.14 first on PATH:
python3 -m unittest test_m3t2_observer test_m3t3_observer \
  test_m3t2_fixtures test_m3t3_fixtures

# From the worktree root, after build.sh --link-only selects the clean pin:
env -u CARGO_TARGET_DIR RUSTC_WRAPPER= CARGO_BUILD_JOBS=4 \
  RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 \
  XLATE_X86JIT_COMMIT=e0be30d79db52b52a7b6c631512ac705d5e7c827 \
  XLATE_SIGNAL_SAFE_EXIT_CONFIRMED=e0be30d79db52b52a7b6c631512ac705d5e7c827 \
  X86JIT_DIR="$HOME/src/unemu-org/x86jit-pins/e0be30d" \
  cargo test --offline --locked -p orbis-xlate \
    --manifest-path runtime/orbis-xlate/Cargo.toml
```

Logs: `/private/tmp/m3t3-e0be30d-{host,cargo}.log`. The initial Python attempt
selected the older system interpreter without `tomllib`; the passing run used
installed Python 3.14. No kernel/image build, VM, shared build-area access or
commit occurred. The V11 count of 41 unexercised block cells is historical;
fresh runtime/artifact bindings and a later authorized VM run must establish
live coverage. Beads remains unavailable: opening the shared gate/Dolt locks
returns `operation not permitted`; no bead was claimed, changed or closed.

P2 review follow-up: stage10 RUN_RETURN now carries the runtime-validated
encoding length in its existing `detail` scalar; stage19 retains the instruction
RIP. The observer requires length 2–15 and exact `instruction RIP + length ==
resume RIP`, with the same dispatcher/image/epoch/call binding. Conservatively,
zero denotes no qualifying owned path; old zero-length records cannot earn
syscall-path proof. No REPORT number, XI structure layout or decoder version
check changes. Dedicated replay mutations RIP−1, RIP−13 and prefixed RIP+1
inside the encoding all reject; valid unprefixed and prefixed controls pass.
Validation: **51 M3t-3 Python observer/fixture tests** (Python 3.14,
`TMPDIR=/private/tmp`) and **156 runtime Cargo tests** pass with the builder's
environment and `X86JIT_DIR` at e0be30d. Cargo's worktree-local temporary
directory was removed. No kernel/image build, VM, x86jit edit or commit occurred;
Beads remains unavailable through the shared gate/Dolt locks.

**Exec block witness (2026-11-08).** V12's `xlate-checks.log` and `results.log`
contain identical capture records: the default exec/block leg has 15 paired
returning exec exits and three terminal child exec exits without stage19;
postcommit has one more missing child row. All four follow child phase7, with
no child cell marker. The generated D predicate required `self->m3_cell` or
`m3_active[pid] && M3_DETAILED` even for tagged syscall rows; phase7 clears
`m3_active`, and the parent's thread-local marker does not reach the child.
Stage10 was ungated, explaining all six reported gaps (two aggregate legs and
four cells). The narrow fix captures every owned tagged syscall row before
cell/dedup filtering, preserving its old-image ledger edge through exec-success.
Runtime emission already precedes terminal forwarding; no upstream change is
needed at e0be30d. Path kind, registered compiled PC/optional exact site, complete
encoding, immediate same-dispatcher/image/epoch/call binding and exact
instruction RIP + length = resume RIP checks remain intact. New tests execute
the generated predicate, replay all four child exec cells with negative bindings,
and verify cold interpreter/block exec witnesses precede terminal forwarding,
including prefixed encodings. Validation: **53 M3t-3 Python tests** pass with
`TMPDIR=/private/tmp`; **157 Cargo tests** pass with the builder's environment,
`X86JIT_DIR` at e0be30d and a subsequently removed worktree-local TMPDIR.
V12 remains NOT EXERCISED: its filtered rows cannot be recovered and its
stage10 encoding lengths are zero (before the exact-length follow-up). Fresh
runtime/observer bindings and a later authorized live run must establish coverage.
No kernel/image build, VM, x86jit edit or commit occurred. Beads search/create failed on the
shared gate/Dolt locks with `operation not permitted`; no bead was changed.

## Capture transport compression

2026-11-08, `spike/s32-m3t3-c8f`, based on `dfb4d45e`. The path is
`m3t2/run.sh` / `m3t3/run.sh` → `Run.sh` framing → `script(1)` pty →
`/dev/cuau1` → QEMU serial `RESULTS` → host `Channel` / `step_frame`.
Both observers already include DTrace stderr in their capture output.

`capture_transport.py` now spools complete M3t-2/M3t-3 command stdout/stderr
privately in the guest, including public staging, then runs FreeBSD base
`gzip -1 -n -c` and `b64encode` as separate checked commands. Exit cleanup
removes the temporary raw/gzip files; peak temporary-disk use increases by
one raw capture plus its compressed copy. Packed and typed modes share this
path. Existing nonce/step framing surrounds a versioned envelope with an exact
header, canonical base64, terminator and final seal. The host requires one
complete gzip member with valid CRC/length: corruption, truncation, extra
members or trailing data cause `capture transport FAIL` before any partial
text reaches an observer. Historical UTF-8/CR normalization follows decoding;
decoded session markers still fail and vmlib scope diagnostics remain visible.
The plan digest binds the transport version, so stale images fail at startup;
normal payload/plan restaging is required before a live run.

`results.log` now stores compressed wire envelopes for these groups;
**`xlate-checks.log` stays decompressed**, including drops/errors and private
verdict details. Observer grammars/verdicts are unchanged. Only raw/public
exact block, region and chain legs now return failed checks without launching:
`NOT EXERCISED: DTrace drops on compiled exact tiers (op-xe1.26.6.3.1)`.
Other legs retain their existing policy, including public compile-deferral.

Private M2R1 measurements: the saved native exact capture is **31,251,811 →
1,036,942 gzip bytes (3.318%)**. All 42 captures total 1,931,598,646 raw bytes →
89,261,263 gzip bytes → about 123.72 MB serial text including base64/CRCRLF
(6.405% of raw). Omitting the six compiled exact captures and already-deferred
public compile-deferral leaves 900,054,400 raw bytes → 40,262,026 gzip bytes →
**55.81 MB serial text: 6.2 minutes at 150 KB/s**. Actual saved logs are about
1.93 GB each; the two files represent one transfer. Compression alone models
`24 + (193 - 24) × 0.06405 ≈ 35 minutes`; keeping the full 24-minute execution
allowance plus retained-leg transfer gives about 30 minutes. Estimate **30–40
minutes instead of 3h13m**, allowing for compression/parsing. This is not a
measured gate: guest gzip throughput is unknown and parsing retained
decompressed text still costs the same.

**177 host tests passed**, including a 256 MiB round-trip, actual base tools,
producer failures/cleanup, strict corruption/framing checks, typed/packed and
stale-plan checks, exact-leg selection and both observers' drop diagnostics.
Replaying the saved native capture preserved bytes, verdict and private detail
exactly; its original failure remains a failure. Host compression/decode took
0.031/0.015 seconds; verdicts took 0.325 seconds each way. No saved text entered
the checkout.

```sh
TMPDIR=/private/tmp PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=tests/orbis \
  M3T_CAPTURE_REPLAY=/Volumes/Dane/orbkit-dev/private/s32/m3t3-M2R1/xlate-checks.log \
  python3 -m unittest test_capture_transport test_m3t2_observer test_m3t3_observer \
  test_m3t2_fixtures test_m3t3_fixtures test_run test_selection
```

Two existing privacy-policy tests require outside-checkout destinations, so
validation used auto-cleaned synthetic `/private/tmp` directories after an
initial worktree-local TMPDIR attempt; that local directory was removed.
Beads creation failed on shared Dolt `openat LOCK: operation not permitted`;
no issue was claimed/closed. No VM, kernel/image build, shared build-area access,
commit or push occurred.

## Full gate regression

The diagnosis below is historical. The supervisor's 2026-11-09 decision classifies
this as a contract defect and supersedes its proposed harness migration; see
[Native default for unselected images](#native-default-for-unselected-images).

2026-11-09, diagnosis on `spike/s32-m3t3-c8f` (`dfb4d45e` plus
`9ba52086`). Private evidence: `~/src/orbkit-dev/obj/check/20261108-214646/`
(147 PASS / 467 FAIL), compared with `20261107-191625/` on M3t-2
(410 PASS / 111 FAIL). These totals include separate unexercised M3 cells.

**Cause: the basic harness was not migrated to mandatory exec destinations.**
Packet E (`770d2ef4`) replaced basename-based translator selection with
`sce_xi_exec_select_image`: every recognized Sony executable requires its
actual vnode in `debug.sce_xlate.exec_manifest`, even an initial native
`jexec`. An empty manifest returns ENOEXEC before `exec_new_vmspace`.
`run.py` still launches the basic fixtures without publishing any destinations.
M3t-2's selector returned success with no translator for an unmatched basename.
This explains the regression without invoking the translator/runtime at all.

The first bad command is **frame 8, syscalls**, immediately after eight passing
setup checks. New `orbis/results.log:58–71` has shell fallback and `rc=2`;
the old run's `:58–73` has `rc=0`. Frame 9 then has ELF and SELF statuses 2
(`:85,88`), while hiding/restoring libkernel succeeds. The selector's refusal
has no kernel diagnostic; the old console has syscalls' expected unsupported
operation messages, whereas the new console's first SCE diagnostics are the
subsequent intentional malformed-SELF refusals. SHA-256 comparisons confirm
identical authored `syscalls`, `syscalls.self`, `static_orbis`, `ipmi_server`,
`parallel_orbis`, and `dynlib/{dynlib_test,dynlib_test.self,kernel_profile_test,
unresolved_test,priv_needed_test}` artifacts. No original library was inspected.

Ordering excludes leaked observer state as the initiating cause: setup →
syscalls → self precedes xlate (frames 40–73), M3t-3 and M3t-2 (74–114).
The first packed manifest write is in frame 41. The xlate/M3 wrappers save
and restore the old manifest, translator, flags and signal controls; M3t-2's
special DTrace cap is also restored. Restoring the initially empty manifest
continues to deny basic groups. No evidence here calls for a DTrace-knob fix.
The new immutable XI_START snapshot, terminal exec adapters, signal hooks
and x86jit pin cannot explain this pre-replacement initial-launch refusal.

The later bad-entry messages from `exec_errno_native`, `sh` and `jexec` are
the hardening group's intentional negative fixtures; the previous run has
the same messages. They do not diagnose the 11 failed dynlib-hardening
assertions, which depend on the unlaunched `dynlib_test`. Missing executions
likewise explain absent syscall/S04/T4 observations and the 43 IPMI ready-line
timeouts. All 13 retained `title-swap-rc` and `title-restore-rc` values are zero;
title exec admission, rather than the directory swap, is broken.

**Narrowest compatible fix:** migrate basic harness launches to explicit
`native-oracle` destinations, retaining strict kernel selection. For example,
authorize `/jails/sony/root/orbis/syscalls` before frame 8, and both that
vnode and `syscalls.self` for frame 9; authorize the dynlib executables and
`/jails/sony/app0/eboot.bin` for their respective groups. Save/restore the
complete prior manifest on success, failure and interruption. Publish after
any executable copy/replacement: app-sandbox, trophy, registry, LVD, nmount
and the dynlib profile tests create new executable vnodes inside their drivers.
Include their actual helper/self-exec destinations, obey the 32-row bound and
deduplicate aliases. A global basename scan or restoring implicit native
fallback would defeat XI v5's documented unselected-image refusal.

Conservative decision: **no production fix applied**. The kernel behavior is
intentional (`runtime/orbis-xlate/XI.md`, exec contract); a correct harness
migration needs those driver-local publication points, not a speculative
one-line fallback or a partial list presented as a full fix. Extended the
production-selector host test to exercise initial native launch with empty
policy, explicit oracle admission without a translator, refusal of another
vnode, and refusal again after restoration. All 72 selector/exec, manifest-shell,
selection and runner host tests pass using the sandbox's system temporary
directory and excluding the FreeBSD-header syntax check. The initial invocation
under `/private/tmp` had 10 subcase failures in the existing C1 shell test: its
sequential path replacements turn that destination into `/private/private/tmp`,
so it exits before any sysctl or launch. Changing only the temporary directory
resolves those failures; this is separate from guest admission.
No kernel/image build, VM, commit or push was performed. Beads creation failed
on the shared gate/Dolt locks with `operation not permitted`; no bead changed.

**Separate M3t-3 orchestration proposal (not implemented):** under check.sh's
existing lock, prepare/stage payloads with `run.py --prepare-only --no-image`;
generate a private public plan with `m3t3_orbdata.py` when its inputs are
available; run `m3t3_observer.py --out "$LOGS/orbis" --public-plan <private-plan>`;
then run `run.py --no-build --prepare-only --m3t3-manifest
"$LOGS/orbis/m3t3-evidence.json"` to repack the bound commands and build the
sole image. Smoke and `run.py --no-build --no-image --m3t3-manifest <same-file>`
must consume that image and binding. Fail preparation on stale/mismatched
identities; retain missing-input/unexercised failures. Do not bind after the
image build: the manifest changes the packed command plan and stages the
private public delta. Today check.sh omits this binding, so its M3t-3 cells
report `BLOCKED: bind private artifacts with --m3t3-manifest` and launch no
M3t-3 commands. Fixing that orchestration alone will not fix basic exec.


## Native default for unselected images

2026-11-09, supervisor decision implemented in this worktree (uncommitted).
Packet E's blanket manifest requirement was a contract defect. On amd64,
`sce_xi_exec_select_image` now permits an unselected Sony image to execute natively
without a translator, restoring M3t-2 behavior for titles, services and basic gates.
`debug.sce_xlate.exec_strict` defaults to 0 and accepts only 0/1; setting 1 retains
pre-replacement ENOEXEC. Explicit translated/native-oracle destinations retain
vnode identity and missing-translator/postcommit semantics. Selected Sony exec
chains always require selection, including native-oracle activation; the selection
identity is independent of translated XI state. M3t-3 saves, sets and restores
strict=1 for every leg, including its native refusal calibration.
Arm64's pre-M4 stub exposes read-only strict=1 and cannot execute Sony natively.
The dated amendment in `runtime/orbis-xlate/XI.md` records these choices; no
architecture chapter or ADR was edited.

`run.py` now automatically binds M3t-3 when the full gate or group selects it.
After payload/title staging and before packing/image construction, it generates
`m3t3_orbdata.public_plan` from ORBDATA when available (or uses an explicit
`--m3t3-public-plan`), calls `m3t3_observer.prepare`, and rebuilds both command
plans with that binding. Thus check.sh's existing prepare/image/smoke/run order
needs no extra build or VM. Its `--no-build --no-image` invocation reuses the saved
binding and validates source, observer, pin, fixture inventory/artifacts, plumbing
and private delta before VM launch. Missing/stale bindings fail preparation;
missing orbdata or staged title library retains the public rung's existing
DEFERRED/unexercised status while raw cells run.
All generated plans, evidence and private deltas stay in the private output tree;
metadata files have mode 0600. Existing guest and observer FAIL conditions remain.

Validation: Python 3.14.7, `python3 -m unittest` from `tests/orbis`: **157
focused host tests PASS** (M3t-3 gate/observer/fixtures, manifest shell, selection,
runner, title and five XI exec tests). The external FreeBSD-header syntax test
was excluded to respect the shared-source restriction. The temporary directory
inside the worktree was removed; private binding tests used disposable system
temporary directories as required by the existing private-output checks.
`cargo test --offline --locked -p orbis-xlate` from `runtime/orbis-xlate/xlate`
with build.sh's environment and `X86JIT_DIR=~/src/unemu-org/x86jit-pins/e0be30d`:
**157 PASS**, with existing compiler warnings.

The broader **477-test** run had three failures. Isolated rerun reproduced the
unchanged launcher test's `QEMU_MACHINE` override mismatch and the builder test's
expectation that deferred `thread_suspend` belongs to M3t-3 core. The third,
`test_churn_sampler_uses_each_checkpoint_and_the_run_pid`, passed in isolation
(the broader run sampled one checkpoint instead of three). The launcher,
builder and sampler implementations match HEAD; no assertion was weakened.
`git diff --check` and shell syntax validation pass. No kernel/image build, VM,
shared build-area access, x86jit edit, commit or push was performed. Beads remains
unavailable (`openat LOCK: operation not permitted`); no issue was claimed,
changed or closed.

Review follow-up on `0239ec69`: selected Sony exec chains retain strictness
through native-oracle activation and fork; never-selected launches retain the
native default. Runtime and staged libkernel identities are bound and checked
before reuse; old bindings conservatively require fresh preparation. Subset runs
reuse the full image's bound master plan, and external manifests validate and
stage their companion private delta before packing. The launcher intentionally
pins `pc-q35-11.1`; deferred `thread_suspend` stays outside M3t-3 core selection,
so both stale development-test expectations were corrected. Validation: **183
host tests pass**, including all requested regressions, with TMPDIR inside this
worktree and removed afterwards. Privacy fixtures model sibling source/output
trees without relaxing production checks. External FreeBSD-header checks were
excluded; no kernel/image build, VM, shared-source/output edit, x86jit change,
commit or push occurred. Beads remains blocked by shared database lock permissions.

P2 preparation/reuse follow-up (2026-11-09): an `--only events` preparation
packs an unbound master without M3t-3 commands and creates no M3t-3 evidence.
Reuse now reads the existing plan digest recorded in `extra/root/orbis/f3-steps`
and compares it with the unbound master before requesting a binding. A matching
unbound plan needs no evidence, even if stale evidence is left in the output
directory. Otherwise reuse validates the saved binding, reconstructs the bound
master, and requires its digest to match the recorded packed plan exactly.
Thus a full prepared image retains its binding and digest during subset reuse;
M3t-3 subset preparation also requires and validates its binding on reuse.

Conservative choice: missing or ambiguous plan records, mismatched reconstructed
plans, and M3t-3 selection against an unbound image fail before VM launch and
require fresh image preparation. No new metadata format or packed-plan digest
change was introduced. External manifest delta staging and runtime/libkernel
hash binding remain intact.

Validation: **121 tests PASS** with
`TMPDIR="$PWD/.tmp-m3t3-review" PYTHONPATH=tests/orbis PYTHONDONTWRITEBYTECODE=1 python3 -m unittest test_run test_m3t3_gate test_m3t3_observer test_orbis_dev`.
The regressions perform real planning/packing with image construction and VM
launch mocked; they cover absent/stale unused evidence, missing required
evidence, changed runtime, mismatched digest, missing/ambiguous plan records,
and all three preparation/reuse combinations above. `git diff --check` passes;
the temporary directory inside this worktree was removed. No build, VM, commit,
push, shared source/output access, x86jit change, architecture/ADR edit or Sony
material was introduced. Beads issue creation failed on the shared gate/Dolt
locks (`operation not permitted`); no issue was created, updated or closed.
**XI v5 bench (2026-11-09).** Both failed captures have empty stdout in all
three bench legs and native status 0, but translated/FP status 124: see
`20261108-214646/orbis/results.log:9115-9137,84585-84589` and
`20261109-072429/orbis/results.log:9107-9129,84577-84581` under the private
check-log root. Their translated/FP aggregates contain only 70499/69922 and
71690/70746 calls, respectively, across about 19.7 seconds. The v4 captures
`20261107-191625` and `20261107-210329` have status 0 and 100000 calls in every
leg; translated loops take about 8.0/8.5 seconds. The fixture assembly, 20-second
default leg timeout and 2280/2400-second outer harness budgets are unchanged.
V5's manifest selects the translated legs successfully (CONFIG is present);
there is no stdout REPORT contamination, and STATS is absent because timeout
kills the process before completion. Compared with v4, `run.rs` calls
`lifecycle_service` at execution/completion checkpoints, and
`threads.rs::service_slot` issues QUIESCE even for an idle lifecycle, alongside
the new owned-engine dispatch work. The observed rate projects to roughly
28 seconds for the loop alone; the captures do not isolate individual overhead
costs. Only `xlate_bench:xlate` and `xlate_bench:fp` now receive 60 seconds,
including the trailing 1000-block compile proxy. The verdict still requires
status 0, empty stdout, exactly 100000 calls, CONFIG/STATS, placement and census.
Host tests replay the captured timeout/partial aggregates and exercise the real
launcher with a slower stand-in; the budget test fails with the original
20-second launcher. A new live pass remains for the independently running gate;
no build or VM was run here.

Bench-fix validation: `python3 -m unittest` ran all five non-build classes in
`test_xlate_trace.py`, plus `test_exec_manifest`, `test_selection`, `test_run`
and `test_capture_transport`, with TMPDIR inside this worktree: 313 tests,
310 passed, one optional private-capture replay skipped, two existing failures.
The churn sampler again passed in isolation. The path-policy test assumes its
temporary output is outside the checkout; it passed with a separate test checkout
root inside the worktree, preserving the required TMPDIR and symlink checks.
Both new bench tests pass. The fixture build/disassembly class was excluded
under the no-build instruction; runtime code is unchanged. `git diff --check`
passes; the temporary directory was removed. Beads creation failed on the shared
gate/Dolt locks (`operation not permitted`); no issue, commit or push was made.


## Fast idle path

2026-11-09, op-xe1.26.20, prepared on spike/s32-m3t3-perf from e89a58c5.
The XI v5 TCG regression above motivates removal of idle service crossings;
no new live timing, kernel/image build or VM run was performed in this worktree.

The conservative protocol uses the existing registered host slot: byte52 is a
kernel-published uint32 service snapshot, advertised by the output-only start bit
SERVICE_WORD (0x10000). R starts it nonzero and loads it without a syscall;
K publishes it on owner return after the guest completion/leave. All live632
requests count, including ready entry holds, as do queued signal admissions and
unreleased lifecycle epochs. The callback hint remains independent. Without the
capability, runtime defaults to the old service path. ABI layouts and v5 version
stay fixed; the dated amendment in runtime/orbis-xlate/XI.md defines ownership,
compatibility and the complete race argument.

The decisive ordering is leave versus admission under PROC. An active-entry
request already made ready must be represented by the return snapshot, hence
CTL8 still precedes CompletionReady/Imported and waits for633. A request admitted
after leave cannot reuse that old entry and remains unready. Existing kernel
MOD3/ASYNC forces engine exit/slow service; if the next GUEST entry wins the race,
that entry establishes readiness and its return forces the completion gate.
A lifecycle cannot freeze until its member ACK and drained leases/tokens; no
snapshot substitutes for those. Signal admission and native mask authority stay
unchanged. This avoids remote user-memory writes under PROC and new pinned-page
lifetimes, at the cost of a four-byte owner copyout on kernel return.

With zero service and no callback hint, ordinary translated calls skip completion
QUIESCE/CTL8 and execution QUIESCE/CTL8/empty SIG_DELIVER/QUIESCE/CTL8. A one-time initial service pass still learns the kernel registration generation,
including after fresh child registration; an unbound identity forces that pass
even if the word is already zero. The dispatch crossing-count Cargo test runs
100 authored syscalls through both policies:

| Policy | Initial drain | Crossings per idle guest call | Total for 100 calls |
| --- | ---: | ---: | ---: |
| Previous XI v5 | 5 | 8 (1 GUEST + 7 service) | 805 |
| Service-word fast path | 5 | 1 GUEST | 105 |

These are explicit crossing counts using the dispatch test doubles, excluding
optional instrumentation and terminal trap handling. They do not predict a new
TCG wall time; the full gate in the separate worktree must measure that.

REPORT17 retains its execution/completion typing and is emitted only when CTL8
is actually called. The M3t-2 regression test accepts ordinary idle entry/leave
pairs without completion boundaries while still rejecting an unmatched return.
Committed417 conservatively retains a completion CTL8 even when idle, preserving
the decoder's corresponding successful-completion/import requirement. Neither
M3t-2 nor M3t-3 observer/decoder acceptance code changes. The held-read Cargo
regression now enters through the fast-path predicate, then forces CTL8 while
held, rebuilds on EINTR, and only marks/imports after modeled633. Production
kernel doubles cover the ready-held predicate versus notification pending,
after-leave admission, service persistence through ACK, and late ASYNC.

Validation (host-only, Python 3.14.7 selected explicitly because the system
Python 3.9 cannot parse the existing xlate tests):

- `python3 -m unittest` over test_m3t2_fixtures, test_m3t2_observer,
  test_m3t3_fixtures, test_m3t3_gate, test_m3t3_observer, test_xlate_trace and
  test_xlate_join_exit: **350 passed**. TMPDIR was inside this worktree; the
  scratch tree and baseline archive were removed after validation.
- `cargo test --offline --locked -p orbis-xlate -p xi-abi` with build.sh's
  RUSTC_WRAPPER/CARGO_BUILD_JOBS/RUST_LIBC_UNSTABLE_FREEBSD_VERSION,
  XLATE_X86JIT_COMMIT and XLATE_SIGNAL_SAFE_EXIT_CONFIRMED environment,
  X86JIT_DIR at the existing e0be30d pin: **160 translator tests, 2 ABI tests,
  1 C/Rust ABI probe passed**. Existing upstream libc symbol-signature warnings
  remain; x86jit was not edited.
- `python3 -m unittest test_xi_decode test_xi_signal test_xi_threads
  test_thread_suspend_xi`: **14 passed**, including production kernel header
  syntax and ASan/UBSan doubles. The transport test now honors TMPDIR rather
  than using its hard-coded scratch root.
- An expanded 385-test run initially found one expected output-flag assertion
  needing SERVICE_WORD; it was corrected and passes in the 14-test run above.
  Four other failures reproduce unchanged in a scratch `git archive` of
  e89a58c5: `test_xi_m3_report`'s call_phase assertion;
  `test_xi_trap`'s async-report lock assertion and missing
  sce_thread_has_record double; `test_thread_suspend`'s group-selector
  expectation. These unrelated fixtures were left unchanged. The archive is
  temporary, inside this worktree, and is removed with the test scratch tree.

Beads access/claim was attempted but the shared Dolt store reports
`openat LOCK: operation not permitted`; no bead was closed or remote sync run.
No commit was created. Architecture/ADR amendment proposal: adopt the protocol
and ordering rules in the XI amendment above after the supervisor's full gate;
workers made no architecture/ADR edits.

Adversarial review follow-up, 2026-11-09, based on aa405832: the production
`Process::service_pending()` predicate now forces slow lifecycle service when
the inventory is closed, the slot is missing or its resources are temporarily
absent. It does not read resources in those cases. A bound ACTIVE_CALL may
return while disposal is clearing its handles or rebuild is binding them outside
the inventory lock. Two regression tests pause the real disposal/rebuild in
those windows, confirm resources are absent and call the production predicate;
they also check closed admission with resources present, open admission with
resources absent, and restoration of the bound/open/idle fast path.

Supervisor decision 2026-11-09 accepts the second P1 as a documented limitation:
the service word is in a guest-writable runtime allocation. A guest can direct
`read()` into that allocation and use kernel copyout to forge zero (idle), with
no band exclusion, then import a held632 completion before633. The race argument
above assumes an unmodified service word. This belongs to the same class as the
existing N2 guest-writes-runtime-memory gap: the guest can only break its own
suspension semantics; security is not a project goal. No code fix is made for
this finding. Later hardening will use a kernel-owned service page mapped
read-only to the guest/runtime. Hardening bead: `op-c1b.37`.

Follow-up validation (host-only): `cargo test --offline --locked -p orbis-xlate
-p xi-abi`, with the build.sh environment listed above and
`X86JIT_DIR=~/src/unemu-org/x86jit-pins/e0be30d`, passed **162 translator tests,
2 ABI tests and 1 C/Rust ABI probe**, including both production-predicate
resource-gap regressions. The seven Python modules listed above ran via
`python3 -m unittest`: **348 passed, 2 skipped**. The skipped cases build static
guest fixtures and SDK-linked guest images; they were explicitly excluded under
the no-build instruction. Python 3.14.7 was used. TMPDIR was inside this worktree
for both suites and removed afterwards. Rust formatting and `git diff --check`
passed. No kernel/image/guest build, VM, commit or push was performed; Beads
remains unavailable on the shared Dolt/gate locks (`operation not permitted`).
## M3t-1 cells in the M3t-3 full gate

2026-11-09, source repair on `spike/s32-m3t3-c8f`, base `ecbdbc06`, pin
`e0be30d79db52b52a7b6c631512ac705d5e7c827`. Read-only evidence is the full Mac
gate at `~/src/orbkit-dev/obj/check/20261109-090936`: `orbis.log:115–139`
reports **8 PASS / 17 FAIL**, including the aggregate matrix. The private
`orbis/xlate-checks.log` contains the isolated sessions; `orbis/results.log`
repeats stdout/status and base tracing, and `orbis/console.log:714–753`
corroborates raw completion followed by three public startup timeouts. No
captured public-library text, state bytes or addresses are reproduced here.

The earlier M3t-1 integration result is not evidence of a new signal runtime
regression in these cells. Its cycle9/11 repairs are recorded in
[s32-m3t1-first-live-run.md](s32-m3t1-first-live-run.md); the subsequent
[U6 audit](s32-u6-x86jit-audit.md) introduces real 100 ms synchronous compile
holds, owned interruption paths, forced regions and still-open deferral
obligations. The current failures separate into stale H expectations, a
measured test-hold timeout, and retained coverage/calibration gaps. No captured
handler/417 state mismatch in the targeted fetch/nested cells requires a
kernel or runtime signal change.

The following rows enumerate the affected cells. “Both” means distinct raw and
public artifacts with the same classification, not substitution of one for
the other. Native1/native2 calibration remains mandatory for each artifact.

| Artifact / cell | Tier(s) | Capture classification and disposition |
|---|---|---|
| Raw `async/spin` | interpreter | **Stale native census**: status0, complete nine markers and CONFIG/STATS; native `clock_nanosleep=105` comes from the installed test hold. H now admits this call only in async hold profiles. Still FAIL for missing compile deferral and unsampled native boundaries; no marker failure in this raw leg. |
| Raw `async/spin` | block | **Stale native census**: status0 and all markers; `clock_nanosleep=103`, `thr_set_name=1`. The name call belongs to the masked compiler worker warmed by M3t-3's test-products driver. After the census fix this cell is NOT EXERCISED for compile deferral. |
| Raw `async/spin` | region | **Stale native census**, plus a retained authored-unit coverage gap: status0, all markers, `clock_nanosleep=79`, `thr_set_name=1`. Its first owned region begins at the spin function's setup prologue, outside the six loop labels carried by this capture. H still rejects that entry; two later entries lie at a loop label. Deferral is also absent. Do not erase this error or expand the allowed entry set from a measured PC. |
| Public `async/spin` | interpreter | **Harness timing** plus stale census: status124, empty stdout, CONFIG without STATS, 2911 native sleeps and 143 guest entries during startup. No authored begin, handler, continuation or pass was reached. Missing-marker/observer/terminal-exit errors are consequences of that timeout, not evidence of failed signal restoration. |
| Public `async/spin` | block | **Harness timing** plus stale census: status124, empty stdout, 2570 sleeps, one worker-name call, 2569 compiled-unit reports, 125 guest entries. The final two units are about111 ms apart: compilation is progressing. |
| Public `async/spin` | region | **Harness timing** plus stale census: status124, empty stdout, 2513 sleeps, one worker-name call, 2512 compiled-unit reports, 144 guest entries. The final inter-product interval is about107 ms. No signal cell was reached. |
| Both `exact/fetch-straddle` | interpreter | **Stale H signal expectation**: native and translated frames agree on SIGBUS10, code12/T_PAGEFLT, trap12, protection refusal and error20/P=0, including RIP and both fault-address fields. H incorrectly required a SIGSEGV code derived solely from REPORT13's map verdict. Corrected replay PASS. |
| Both `exact/fetch-straddle` | block | Same **stale H signal expectation**, plus the stale requirement to execute compiled code for an instruction refused by the fetch policy. Require LifterFetch with the exact last-page-byte instruction and next-page denied byte. Corrected replay PASS is precise refusal proof, not compiled execution credit. |
| Both `exact/fetch-straddle` | region | Same two **stale H expectations** as block. Corrected replay PASS with LifterFetch, zero host/site/width, complete native state equality and the owned refusal/admission binding. |
| Both `exact/fetch-straddle` | compiled-helper, lifter-fetch | These isolated sessions run the complete fixture. The same signal-code correction applies when interpreting their fetch cell; descriptor5 is required in every profile. Both replay PASS. No helper execution is inferred from a refused fetch. |
| Both `nested/altstack` | block | **Stale H transfer-site expectation**: the authored `xor eax,eax; load [rax]` takes a checked null fault, with compiled-block identity and zero transfer-site/width. H treated it as an actual host memory transfer. Select the existing checked-null validator only for this cell's SIGSEGV event and additionally require address0, error4, MAPERR1 and trap12. Corrected replay PASS. |
| Both `nested/altstack` | region | Same **stale H transfer-site expectation**. The nonzero region entry must still match the independently reported compiled-unit host range. Zero transfer-site/width is required, not invented. Corrected replay PASS. |

Private session line ranges in `orbis/xlate-checks.log`: exact raw93752–106273,
exact public106276–213477, async raw213480–214558,
async public214565–224434, nested raw272658–273896,
nested public273899–322265. Both nested interpreter cells and every native
calibration for exact/nested already pass. Both native async runs sample the
same single loop boundary; the raw interpreter also stops at two other authored
boundaries. H retains the requirement for independent native state at those
boundaries. Every raw interruption reports `deferred=0, kinds=0, count=0`.
Installing a hold, counting sleeps or observing an ordinary compiled boundary
does not discharge the compile-critical-section overlap requirement.

The other matrix cells keep their existing classifications:

| Cells, independently for raw/public | Classification after this repair |
|---|---|
| `exact/load`, `store`, `rmw`, `vector`, `x87-helper`, `split-store`, `rep-progress`, `retry`, `deadflags-load`, `deadflags-rmw` | Existing exact-state/tier passes retained. No transfer-site exemption was added here. |
| `edit/state`; `shadow/trap-dfl`, `trap-ign`, `trap-masked` | Existing passing artifact matrices retained. |
| `coherence/rewrite`, `remap`, `reprotect`; `wait/eintr`, `restart`, `restart-edit`; `shadow/query`, `ignored-blocked`, `nodefer`, `action-mask`, `reset-dfl`; `nested/same-ast` | Native/interpreter passes retained; block/region remain NOT EXERCISED where their nonfaulting execution witness is absent. Counts and REPORT rows cannot promote them. |
| `s28/frame` | Native passes retained; block remains red for missing nonfaulting execution and required FaultMetadata evidence. No new signal-runtime failure can be inferred from absent observation alone. |

**Narrow changes.** H admits native sleeps only for async interpreter/block/region
profiles, and worker naming only for async block/region. Startup kill is still
limited to one; descriptor/process/file calls remain disallowed. No REPORT rows
were removed, reinterpreted as guest markers, or used to manufacture execution
credit. Raw stdout already contains all required markers; the public stdout is
empty, with no REPORT contamination. Fetch validation admits only the named
SIGBUS/T_PAGEFLT protection case or the existing verdict-specific SIGSEGV pair;
it also checks si_trapno. Native signal, error, state and queue comparisons remain
exact. Nested checked-null validation retains tier/host/entry ownership and
rejects a supplied transfer site or non-null frame.

Read parked commit `737b8e77` for context. Only its fetch-straddle rule and
corresponding test-profile coverage were applied: fetch approval/lifting occurs
before backend execution in every profile. H now passes the actual profile to
the strict descriptor validator; the Rust fetch test exercises interpreter,
block and forced-region configurations and verifies PATH_SITE/PATH exactly.
The unrelated suspend drivers, decoder and kernel changes were not merged.

The public async translated legs now receive 3600 seconds each, matching the
already documented **Compile-deferral timeout** allowance above: comparable
public startup materializes about 22294 units, and the held case projects to
about 2500 seconds. Native public legs retain 300 seconds; raw legs retain 60.
`m3_budget` now sums actual leg limits: 11640 seconds for the public async matrix,
with the caller's existing additional 120-second host allowance. Saved status124
captures still fail. This bounded allowance is not a live completion claim or a
waiver of markers, native calibration, compile deferral or tier proof.

**Pin audit / upstream disposition.** Read the pinned checkout without edits.
`git log 5a04b74..e0be30d` contains exactly one commit, `e0be30d` (execution-path
evidence on Syscall exits). Its changes add/clear syscall evidence and store the
SYSCALL instruction RIP; interruption evidence retains the same path/RIP
accessors through `ExecutionEvidence`. Fetch policy, checked-null lowering,
compile holds, signal recovery and ExitRequest semantics are unchanged. No
upstream fix is indicated by these captures, so no speculative x86jit change
request is filed. The raw region prologue-entry case needs an independently
bound authored function/region-entry inventory before acceptance; its current
six-label capture cannot establish that larger set. Missing native boundary
samples and real compile overlap require a controlled later capture. Preserve
all three limitations in the next gate.

**Host regression coverage.** `test_m3t1_full_gate.py` reproduces the captured
census counts, SIGBUS/error20 policy frame, checked-null path with no transfer,
and public empty-output/status124 outcomes using authored synthetic state/PCs.
Negative cases retain wrong signal/error/trap, wrong path/host/site/null-frame,
unknown native call and duplicate startup-kill rejection. The real runner's
shell timeout selection is executed on the host and compared with every
enclosing leg budget. Optional `S32_M3T1_CAPTURE_LOG` reads the six original
sessions in place and verifies all fetch/altstack rows pass while async remains
red for its independent gaps; it never rewrites or copies the capture.

Validation used Python 3.14.7 (`python3 -m unittest`) and TMPDIR at
`tests/orbis/.tmp-m3t1` inside this worktree:

- **71 focused tests PASS**, including all eight new regressions, optional replay
  of the six private sessions, M3t-1 fixtures/witnesses, fault/execution path
  validators and the complete `test_xlate_trace.M3Integrity` class.
- The broader **265-test** selection also covered `XlateTrace`, `XlateLints`,
  `SonyTrace` and `M2t3Trace`. It found one stale witness assertion expecting a
  valid fetch-refusal matrix to fail; corrected with the related parked-commit
  expectation and verified by the final 71-test selection. Two Sony launcher
  subcases hit their existing five-second host test timeout in that broader
  run; the unchanged launcher test passed both subcases in isolation (one test,
  0.738 seconds). No launcher timeout or assertion was relaxed. The build/
  disassembly class `XlateBuild` was excluded under the no-build instruction.
- **157 Rust tests PASS** from `runtime/orbis-xlate/xlate` using
  `cargo test --offline --locked -p orbis-xlate`, build.sh's `RUSTC_WRAPPER=`,
  `CARGO_BUILD_JOBS=4`, `RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15`,
  `XLATE_X86JIT_COMMIT` and `XLATE_SIGNAL_SAFE_EXIT_CONFIRMED` set to the full
  e0be30d pin, and `X86JIT_DIR=~/src/unemu-org/x86jit-pins/e0be30d`. Existing
  upstream libc-signature, unused-mut and SDK-query warnings remain.
- Shell syntax, changed-Rust formatting and `git diff --check` pass.
  The worktree TMPDIR was removed after testing.

All changes remain uncommitted. No target/kernel/image build, VM, shared
source/object write, pin edit, architecture/ADR edit, commit or push was
performed. Beads creation is blocked by
the shared workspace gate and Dolt `openat LOCK: operation not permitted`;
the Beads skill is absent at both configured paths. No substitute tracker was
created and no issue was closed.

## Gate time reduction

2026-11-09, owner's Simplify policy: M3t-1 public variants retain mandatory
`native1`/`native2` calibration and their existing interpreter tier. Every
compiled public profile is reported NOT EXERCISED without profile setup or
launch: "public variant runs native and interpreter only; compiled tiers are
covered by the raw image". The three `xlate_sig_async_public` hold profiles
(`interpreter`, `block`, `region`) instead report "public startup under the
compile hold exceeds the leg budget; the raw image covers this cell".
The legacy S28 `signal_frame_public` inventory has only a block tier, so it
now runs its native pair only. Raw variants retain all their original legs,
profiles and budgets. No timeout is raised; the unused 3600-second public
async allowance is removed from H, matching the runner's existing 300-second
public / 60-second raw leg limits. Aggregate matrices retain NOT EXERCISED
rows and remain incomplete; any exercised-cell or native-calibration failure
still fails, even in an image evaluated after a skipped image. The coverage
trade-off is loss of public-wrapper compiled-tier comparisons and all public
async translated hold coverage; raw tier/state/deferral requirements and every
exercised verdict rule remain unchanged. Skips never earn a matrix pass.

The read-only source is `obj/check/20261109-090936/orbis/profile.json`, selecting
`kind=step`, `group=xlate`: **4007.0 seconds (66.8 minutes)** across 34 steps.
The 12 public M3t-1/S28 image steps total 2937.0 seconds, including the
923.3-second public async step. Because these are whole-image timings, they
do not isolate native calibration, translated startup or observer overhead.
A conservative equal-cost-per-leg estimate subtracts, for each public step,
`duration_s * skipped_leg_count / original_leg_count`, retaining both native
legs. This saves **1415.8 seconds (23.6 minutes)** and projects xlate at
**2591.2 seconds (43.2 minutes)**; with the other groups unchanged, the
roughly 100-minute full gate projects to about **76 minutes**. If translated
startup dominates, allocating each public step equally across its translated
profiles gives about **27.8 minutes** for xlate (about **61 minutes** for the
full gate), plus retained native/setup overhead. That is an optimistic
scenario, not a measured duration. A fresh owner-run gate must establish the
actual savings; host tests establish selection and reporting only.

Host validation used `PYTHONPATH=tests/orbis python3 -m unittest` with TMPDIR
inside this worktree at `tests/orbis/.tmp-m3t1`, removed afterwards. The
320-test selection covered the xlate trace/lint/Sony/M3-integrity/M2t-3
classes, M3t-1 fixtures/witnesses/full-gate tests, selection and runner tests;
compiler/build tests were excluded. Updated stale runner expectations and
made the external-evidence-path test independent of TMPDIR's location.
The final 70-test follow-up recorded 68 passes and one optional private
replay skipped, with only the unchanged raw churn sampler failing:
it collected one RSS checkpoint instead of three. That sampler passed a
separate isolated run; its suite timing remains a limitation. The final
privacy-path test also passed independently. All 12 raw M3t-1/S28 generated
scripts, mode inventories, leg limits and image budgets compare exactly
equal to committed HEAD. `git diff --check` passes. No build, VM, commit,
shared source/object write or x86jit change was performed; Beads remains
blocked by the shared database lock permissions.
