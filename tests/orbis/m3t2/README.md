# S32 M3t-2 packet H: private observer and verdict

This is spike infrastructure, based on the private slice sections5–9 and the
frozen Q ledger section9 H row. The implementation base is integrated A/K/N/R/F
at7e801222 on `spike/s32-m3t2`. No live measurement, FreeBSD D compilation,
kernel/runtime/image build, or VM acceptance is claimed by the host tests.

`build.py` builds five raw/public pairs (F's four plus U6's cold compile fixture) with `SUPPORT`, assembly extras and
`PUBLIC_DEFINE`, stages these observer tools, and excludes support assembly from
standalone discovery. Their stack/FP allowance retains the fence restriction.
`run.py --only m3t2` selects the new matrix. Every `BUILD_NAMES` alias selects it;
the existing632/633/634 selections keep selecting the native suspend group.
The automatic order is the four independent raw images, their public pairs,
then the original `thread_suspend core`, each native before interpreter.
`xlate_suspend_races` is built and selectable but requires controlled stimuli;
running its victim with no private pipes is an error, never a test pass.

All raw artifacts must stay outside the repository. Run's existing private result
channel and mode0600 `xlate-checks.log` retain captures and parser diagnostics;
terminal verdicts contain only field names, sample counts and named gaps.
No pid provider, USDT, libproc attachment, Sony bytes, or retail kernel analysis
is involved. The independent `m3t2` v2 grammar does not reinterpret saved `m3`
v1 or M3t-1 captures.

## Producers and identity

`observer.py` generates `observer.d`. Persistent D variables and associative
tuples are explicitly typed before predicates/updates. Host tests check the
generated file, declaration order, provider allowlist and byte order. FreeBSD's
D compiler/CTF and live probe availability still need V validation; `-Z` does
not excuse absent evidence.

K's `sce:suspend::{admit,entry,ready,checkpoint-enter,checkpoint-return,copyout,cancel}`
and the added `leave` probe supply kernel evidence. N's
`sce:xi::m3t2-notify` binds registration generation, request and covered token.
Inherited `m3-host`/`m3-hostreturn` prove the actual transport and successful
native return. `m3-host` preserves token/reason in arguments0/1 and now adds the
actual registration generation in argument2; `m3-runtime` REPORT13 supplies the real engine-return image.
REPORT17 is a new test-only report through the existing M3_WITNESS gate. It
synchronously copies the calling thread's registered context before each
CHECKPOINT attempt. Kind c=0 observes the exported ASYNC CpuState; c=1 observes
K's intact CONTEXT or CONTEXT|RESTART completion in SYSCALL/ASYNC state without
publishing the old vCPU. The producer emits a distinct `completion-boundary`
bound to the returning GUEST entry for c=1, resetting the accepted-checkpoint
reference for either kind. Completion evidence never supplies an engine path.
It does not set readiness, import FP, or change any shared structure/version.
Kernel REPORT17 validation has a host production-code adapter test.

Each request binds the capture's run/exec/PID, original632 owner entry and its
registration epoch, target TID/epoch, unique request generation and readiness
source. Its `prior` reference reads the target's latest completed host-return
ID synchronously at admission. That explicit edge binds an earlier unrelated
ASYNC return even when per-thread order alone cannot reach the requesting
thread. It must belong to the same target and actual host registration epoch.
`cell` is a fixed authored/original case ID (zero remains readable for older
authored captures, but cannot supply new compile-deferral proof). TIDs never substitute for object lifetime. Source1 is immutable active
GUEST entry;2 is accepted checkpoint;3 is native calibration. Target completion
has a separate `leave`; it can finish while a source1 snapshot remains frozen.
The producer retains that entry's latest source1 readiness ID through633
until `leave`, independently of the active request. `leave.ready` binds the
same entry/target/epoch even after resume-before-completion; entry and leave
reset this retained slot. Otherwise an unordered later leave could be visited
before the cross-thread readiness and falsely appear to invalidate its entry.
Saved captures missing this edge are not repaired by timestamp sorting.
Each successful634 copy retains all1280 bytes, not a digest or stdout predicate.
Translated ownership is canonical PCB0x20002; native FPU/PCB tags remain explicit.
The native/translated comparison never invents YMM-high or FS/GS-base fields in
the opaque634 tail. F's continuation predicates cover those retained states.

Inherited actual417 commit/native-resume and runtime import witnesses are also
captured. Rejected417 returns cannot manufacture a commit/import. The wait image
requires the successful and rejected417 observations, independently of its
`return417` intent markers. Kernel/runtime machine fields and defined FP payload
must agree at actual import; signal-context opaque bytes have their own meaning.

## Private v2 grammar

One invocation transports exactly one leg:

```text
M3T2-CAPTURE 2 RUN 1 IMAGE TIER PID KERNEL_SHA256 ORBIS_MODULE_SHA256 RUNTIME_SHA256 IMAGE_SHA256 dtrace-monotonic-ns m3t2-v2
m3t2 2 RUN 1 PID TID ORDINAL TIMESTAMP KIND key=value ...
...
M3T2-COUNT NUMBER_OF_RECORDS
M3T2-STDOUT LOWERCASE_HEX
M3T2-END GUEST_STATUS CLEANUP_STATUS TRACER_STATUS
```

RUN is a fresh UUID; exec identity1 binds the stopped launch/runtime instance.
Native launch filters the known proccontrol/jexec launcher chain and observes
its single initial fixture exec; any later exec is a lifetime
replacement and rejected. Translated attachment occurs after initialized runtime
rendezvous, before dispatch. The supervisor's private manifest binds the capture
to the integrated revision/dirty patch, observer hash, VM image and environment.
Capture artifact hashes are actual files in the booted guest, not expected names.

Exact record field sets are `m3t2_observer.SCHEMA`; unknown versions, kinds,
duplicate fields, unexpected diagnostics and partial blobs fail. `blob` is full
little-endian bytes (1280 for snapshots/signal contexts;1024 for XI/CpuState).
Ordinals start at1 per thread. Event IDs are `TID*2**32+ORDINAL`; causal fields
`prior`, `cause`, `boundary`, `host`, `after`, `ready`, `checkpoint`, `entry`, `release`,
`enter`, `commit` reference those IDs, or0 where there is no such boundary.
The parser combines those references with each thread's program order into a
DAG. It accepts CPU-buffer line permutations and rejects cycles, replays and
missing endpoints. Timestamps measure intervals only; sorting cross-CPU clocks
never creates a causal relation. The final independent D aggregation detects
trailing loss as well as ordinal holes. Every owned request/token/call and417
transaction must finish; any error, timeout, tracer drop or incomplete cleanup
fails the capture.

Cycle 1 exposed FreeBSD DTrace framing: `printa` inserts empty aggregation
separator lines, and stderr follows the seal in the private transport. The
parser tolerates those separators and only the exact informational
`dtrace: buffer size lowered to 2m` / `dtrace: aggregation size lowered to 2m`
notices. All other diagnostics, drops, count/ordinal loss and nonzero statuses
still fail; guest, cleanup and tracer statuses are reported separately. The
runner requests 2 MiB per CPU at100Hz normally and 4 MiB at1000Hz for the interpreter
original core leg, with a 128 KiB aggregation budget and fixed
case/metric/outcome keys. For that leg alone it saves `kern.dtrace.bufsize_max`, sets the fraction denominator to32,
and restores it during cleanup. `bufresize=manual` makes an allocation failure
fatal. Full-state records are confined to the companion pass below; the full
stress pass emits aggregations. Zero drops still need fresh VM evidence.
Unsigned64 epochs/tokens use unsigned D formatting; native
sigreturn's EJUSTRETURN remains signed. EXIT reports also retain a sanitized
stop reason independently of rate-limited console messages.

On the eight-CPU VM, double principal buffers now allocate64MiB instead of256MiB;
this excludes other kernel/userland DTrace allocations and the translated process.
The tracer has30seconds to flush after TERM, then a watchdog records whether it
sent KILL. The original interpreter leg also emits one strict numeric
`M3T2-RESOURCES 1` row: sample count, sampled maximum guest/tracer RSS in KiB,
minimum free-page count, page size in bytes, and forced-stop bit. Samples are
taken once per second; they are lower bounds on peaks, not exact accounting or
proof of OOM. A forced stop, missing measurement, malformed row, drop or missing
seal is fatal. Measurements stay with the private capture.

REPORT13 now covers normal Interrupted/CodeSpaceExhausted returns as well as
syscalls/traps. A notification requires its actual host return and subsequent
engine return before REPORT17 when it interrupted the engine. A notification
that reaches R after the engine returned (in its signal drain after a completed
GUEST call, or at its boundary loop outside the engine: back to back after a
release, or after an engine return without guest progress) requires an ASYNC
host token, its matching normal return, and the accepted kernel checkpoint at a
boundary whose export is that engine's (op-xe1.26.7.19). The notification and
return can occur between REPORT17 publication
and CHECKPOINT admission. The decoder binds the last completed return at the
actual `checkpoint` probe, rejects an active token there, and still requires
the matching owner/token/epoch and notification chain. The retained engine exit must precede the host call; no
new engine event is invented. `notify-engine` latency is NOT EXERCISED for this
path; notify-to-checkpoint and hostreturn-to-checkpoint are measured separately.
A direct checkpoint outside the engine needs
no invented notification: any referenced old host return must provably precede
admission, normally through the new admission `prior` reference. Timestamp
order is never substituted for that edge, and a later unrelated return still
fails. Saved v1 captures lack this witness and are rejected by the v2 parser. Missing notify/return/engine events still fail.

Wait-fixture capture retries are accepted stops too: each candidate must have
two identical successful634 copies before either selecting it or releasing it
as an unmet precondition. The selected blocked call retains its additional
copies before and after completion while held. Every accepted request keeps
the strict repeated634 rule; old single-copy captures remain rejected. A
released retry froze the target wherever it ran, so the authored unit/tier
binding applies to the stop the fixture selects for a cell (its last request)
only; a request counts as a retry only when its release precedes the next
admission of the same cell (op-xe1.26.7.19).

Every REPORT17 boundary starts a CHECKPOINT transaction. Kernel wait-loop
`checkpoint` records bind accepted requests within that invocation; repeated
wait-loop probes close at the same return. When no request is active, K emits
only the return: its `checkpoint` field references that invocation's typed boundary
instead. Publication resets the previous accepted-checkpoint reference. Every
transaction must return with matching ownership/request/epoch and rc0 or EINTR;
EINTR requires a fresh successful retry of the same kind before guest execution;
completion retries retain the same entry and mailbox. Missing or
replayed returns and guest engine/entry/handler evidence before return fail.

The running chain is admission → covered token notification → successful host
return → ordinary engine return → exported CpuState → accepted CHECKPOINT →
frozen snapshot →632 return. The entry chain is confirmed original GUEST entry
→ admission → ready ENTRY →632 return; it needs no target acknowledgment or wake.
Full634 copies must equal the frozen bytes and remain equal across completion.
Normal release requires subsequent target execution/entry evidence plus F's
guest continuation/memory assertions. Guest handler/execution/reentry witnesses
while held are forbidden. A real already-entered guest syscall may complete and
import its result while held. Retained CpuState is never reconstructed from634.

Normal release is identified by the actual633 call and successful result around
the matching cancel event. Its internal request error is FreeBSD ECANCELED85;
owner exit uses the same error and is distinguished by operation evidence.
Native calibration uses F's continuation assertions; authored translated cases
also require trace continuation. Original core preserves its immediate
re-suspension allowance. Actual634 is permitted from another thread in the same
process, as in the original owner-exit assertions; each copy/result must bind
to that caller's real634 operation, target, request, readiness and result code.

`guard-enter`, `guard-release`, and `executed` are reserved strict input records
for actual upstream producers, with owner/epoch/request/section/generation and
token/site checks. Any supplied guard requires notification inside its hold and
release causally before readiness. The current generator emits none of them.
Adding a fabricated record, CONFIG flag, warmup, cache count or stdout pass does
not enable an unsupported tier in the verdict.

## Original suite: bounded companion and full stress

`thread_suspend core` first runs a separate authored companion using the same
assertion bodies, with exactly4 completed iterations of each stress case
(4 per wait family). Its nanosleep entry floor is2; the subsequent full pass
still requires50 of100. Setup/read/signal/owner/sleeping-owner assertions also
run in the companion. All its per-event rows, full state, request ownership,
causal ordering, copyout and cleanup checks remain mandatory. The suite reaps
its workers before switching observation modes; no in-flight checkpoint or
request is cut in half at a sample boundary. This is a separate bounded pass,
not a reduction of the stress suite or a promise of stress-wide per-event
causality. Precondition retries in sampled waits remain observable requests.

The real single-write dispatches `M3T2-OBS 1 sample` / `stress` select allocation;
`M3T2-CASE 1 NAME` selects a fixed case ID from `ORIGINAL_CASE_IDS`. These writes
supply labels only. They never supply a request, checkpoint, copy or result.
The initial launch and companion are the only producers of principal-buffer
causal rows. The full stress phase uses kernel SDT/syscall aggregations only,
without per-request dynamic state or full-state printing. Request generations
and tokens never enter aggregate keys. The mode transitions are each counted
once. A separate total-count aggregation seals the sum of all metric counts;
losing even a complete optional metric row fails the aggregate seal. On END the
transport adds, before the principal-row seal:

```text
M3T2-AGG 1 CASE_ID METRIC OUTCOME COUNT
M3T2-MODE 1 MODE COUNT
M3T2-TOTAL 1 SUM_OF_AGGREGATE_COUNTS
```

Metrics are `request`, `ready` (outcome=source), `checkpoint` (accepted request
only), `checkpoint-call` (actual REPORT17 invocation), `checkpoint-return` (rc), `copy` (rc), `cancel` (rc), `host-return` (rc),
`nanosleep` (ready snapshot's actual syscall240), `call632/633/634`,
`return632/633/634` (errno), and `error632/633/634` (nonzero errno).
Replacement `exec` or runtime `stop` keys always fail validation. Unknown,
duplicate, malformed or zero-valued keys fail; absent keys mean zero and must
still satisfy every case's required coverage and consistency checks.

The suite emits `M3T2-STRESS 1 NAME COMPLETED` from counters incremented only
after a whole successful loop; the companion uses `M3T2-SAMPLE-COUNT` instead.
The verdict requires every exact original stress count, every companion count,
every original/companion assertion group, and real detailed samples per case.
It checks per-case request=ready=successful632=cancel, actual634 copy/return
agreement, syscall entry/return agreement, error counters/outcomes, accepted
checkpoint coverage and the nanosleep entry floor. Checkpoint invocation and
return counts must match, including idle attempts and EINTR retries. Several
accepted request generations may share one checkpoint wait-loop invocation;
no per-readiness return is invented for immediate re-suspension. A bounded
per-thread slot binds each return to the case at its invocation, including
idle checkpoints that straddle a case-label change. Accepted generations are
counted under their request case; an invocation can have begun in an earlier
case, so successful-return coverage is required across the whole stress pass. Spin/GC/nanosleep/EVF
request and copy totals must match completed loops exactly; wait families may
include additional accepted precondition retries, while their duplicate632 and
second633 EINVAL counts must equal the30 completed loops. Setup, read, signal,
owner and all8 sleeping-owner cases require their own real request evidence.
The original signal case queues a signal while held, resumes, and checks
handler exit; it performs no634. Only this named case requires zero634
operations/copies instead of a successful-copy floor. All other case floors,
actual copy/result agreement and request/readiness/release checks remain.

Principal drops, aggregation drops (`aggdrops`), dynamic-variable drops,
DTrace errors, missing seals, forced flush termination and nonzero statuses
remain fatal. Aggregate counts establish stress coverage and consistency;
only the bounded companion establishes individual causal chains. The parser
never promotes either form of evidence to compiled-tier or lifecycle acceptance.

## Verdict boundaries and remaining cells

The oracle validates every captured request, includes canceled generations, and
requires actual632 return and bounded request cleanup. Authored exact/REP/wait
requests require repeated actual634 and post-release target progress. Original
requests retain their own assertions: every successful634 must have its actual
copyout, but immediate re-suspension need not give the target a timeslice, and
owner-exit paths need not read634 twice. The original stress aggregation requires300 spin,100 nanosleep,300+500 GC,
8*30 waits and1000 EVF races, plus at least50 confirmed nanosleep entries.
Those full-suite loops and assertions remain unchanged.
F's exact/REP/wait predicates and original core assertions remain authoritative
guest assertions; they cannot supply missing kernel/runtime/tier evidence.
Required sample counts come from F metadata (2000 exact ES-mode cycles,30 REP
partial stops). Private summaries retain count, nearest-rank p50/p95/p99/max,
clock, observer mode and timeout disposition for actual caller632 entry→return,
request→ready, request→host-return, notification→engine, engine→CHECKPOINT and
release→first target progress intervals. Missing components are NOT EXERCISED;
timeouts fail the capture and remain in the private raw artifact. Complete
V latency acceptance additionally needs at least1000
warm spin samples per available tier, separate cold/contention runs, backend,
vCPU allocation/load, native XSAVE/AMD pointer calibration, and a minimally
observed sensitivity pass. No retail approximately1ms ceiling is invented.

Packet U6 pins 7f6ba66 and schedules native, interpreter, block and separate
compile-deferral captures of `xlate_suspend_compile` and `_public`; U5
introduced the block execution proof. The new `actual-compile-guard` cell
publishes readiness just before a distinct cold loop, without warming it first,
checks repeated634/stopped progress and exactly-once633 continuation, then
creates a second guest vCPU that enters a separate cold block through the same
VM/backend. An overlap miss is not retried or accepted as deferral.
Block execution uses an actual interrupted code-map PC and its successful
owning async host return, tied to the admitted request/epoch/target. Each engine
exit also requires REPORT20's actual precise-split-store getter value. Faulting
returns transport `FaultMetadata::path()` separately and bind it to the next
same-thread engine snapshot. Missing or wrong evidence fails closed.

Packet U7 pins 5a04b74 and replaces the chain/region/helper unavailable
producers with owned interruption-path checks. Native/interpreter/block/region
captures run for every automatic image; exact loops add chain and REP adds helper.
Each accepted active-engine request binds req/epoch/target/token/normal return to
its Interrupted path, next engine export and checkpoint snapshot. REPORT25's
published host range independently supplies the compiled entry; staged artifact
`sf_*` symbols supply allowed units and architectural boundaries. Region identity
must equal the actual forced entry. Chain requires chain_link, including self-links.
REP requires Helper/String with the authored caller and 0 < RCX < original RDX.
A returned x87 operation requires the following compiled boundary: x87 instructions
are atomic against interrupts. A helper profile cannot turn another family into REP.

The overall verdict remains false because the M3t-3 lifecycle dependency and
controlled-driver cells remain. Blocked GUEST-entry waits lack an Interrupted
execution boundary, and original-suite compiled cells still lack authored unit
symbols; those gaps remain explicit. Missing execution/compile-overlap evidence
never becomes a pass. Historical `executed` PC rows still decode but cannot
satisfy the new request-specific execution requirement.

The compile-deferral profile now selects flags9216
(witness + test-only compile hold), not exit78. A new v2 `interruption` record
contains req/epoch/token/host/after/deferred/kinds/count from REPORT21 after
Interrupted. Only deferred=yes with compile bit2, matched to this request's
notification and successful async return, its next normal engine export and
checkpoint readiness, can discharge compile deferral. Every authored cell in
the capture needs such a request; original-core detailed admitted case IDs
are checked separately. Begin writes associate numeric cells only and never
manufacture evidence. Count means completed sections, including nested sections,
not requester calls. Other kind bits are lift1/publish4/tier-up wait8/region build16.
Immediate/no-deferral yields remain valid observations and cannot pass the cell.

The bounded hold delays each synchronous materialization by100ms, including
interpreter materialization. Ordinary exact/REP/wait fixture profiles retain
their existing warm/entry semantics; their success never supplies this new cold
compile cell. A notification that misses the compile section stays NOT EXERCISED. No timing, cached unit,
profile, host return alone or unrelated request can substitute. This profile is
separate from warm latency captures. All compile-deferral acceptance is still
unmeasured in U6; DTrace and VM validation belong to the supervisor.

The former `actual-compile-guard` placeholder is replaced by these real
compile-deferral captures. Remaining controlled-driver scenarios in F metadata,
including internal-target, remain individually
NOT EXERCISED until actual-boundary stimuli/captures exist. A guest's stage store
or requester-TID response is not admission evidence. An external driver must
kill/reap its entire owned victim on deadline/failure and treat response-999 as
failure, before submitting a sealed capture. No generic driver is inferred here.

The full original-suite verdict names **M3t-3 lifecycle (fork/exec/debugger)** as
its blocking dependency. Core success never discharges the full suite. Original
stress counts and failure/precondition distinctions are unchanged. Native
calibration and interpreter progress do not imply compiled/deferral, public
wrapper, lifecycle, latency or arm64 acceptance.

The exact core stdout announcement
`M3T2 full-suite BLOCKED M3t-3 guest fork exec debugger lifecycle` is recognized
once for `thread_suspend`, separately from versioned fixture markers. An altered
or duplicate announcement remains an error; it never supplies test evidence.

## Supervisor V commands

Run serially from the repository root using the supervisor's existing source,
firmware, SDK and VM environment. These commands were not run by H:

```sh
export PATH="/Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin:$PATH"
export PYTHONDONTWRITEBYTECODE=1
python3 --version
(cd tests/orbis && python3 -m unittest \
  test_m3t2_observer test_m3t2_fixtures test_m3t1_witnesses \
  test_thread_suspend test_thread_suspend_xi test_xi_decode test_xi_m3_report \
  test_xlate_trace.XlateTrace test_xlate_trace.XlateLints test_xlate_trace.M3Integrity)

umask 077
export MAKEOBJDIRPREFIX=/Volumes/Dane/orbkit-dev/private/s32/m3t2-V/obj
mkdir -p "$MAKEOBJDIRPREFIX"
git rev-parse HEAD > "$MAKEOBJDIRPREFIX/revision.txt"
git diff --binary HEAD > "$MAKEOBJDIRPREFIX/worktree.patch"
shasum -a 256 "$MAKEOBJDIRPREFIX/worktree.patch" tests/orbis/m3t2/* \
  tests/orbis/m3t2_observer.py tests/orbis/test_m3t2_observer.py \
  > "$MAKEOBJDIRPREFIX/source-hashes.txt"
OP_TITLE_REQUIRED=1 tools/check.sh orbis --only m3t2
```

The source hash list includes H's untracked new files; `git diff` alone omits
them. Record the final integrated revision when available.
Record the built kernel/module/runtime/image SHA256s and compare capture headers.
Record backend, vCPUs, host load, accepted x86jit revision, XSAVE/AMD model,
warm/cold and observer/sensitivity mode in the same private manifest. A red
required-cell verdict here is expected until the dependencies above are met;
it must not be waived as a passing partial gate.

After U's actual witness integration and M3t-3 lifecycle availability, re-audit
the accepted pin and re-run this selection. Then run retained regressions and
the mandatory full gate, one heavy job at a time:

```sh
OP_TITLE_REQUIRED=1 tools/check.sh orbis --only thread_suspend --only xlate
OP_TITLE_REQUIRED=1 tools/check.sh all
```

H does not commit, close beads, edit architecture/ADRs, change pins/base patches,
or run builds/VMs. Beads storage was inaccessible in this sandbox (`openat LOCK:
operation not permitted`), so the supervisor must attach this handoff to the
existing S32 packet issue. Host verification and live acceptance stay separate.


The upstream audit, required-cell changes and exact remaining coverage list are
in [the U5 note](../../../docs/research/s32-u5-x86jit-audit.md). No kernel/image
build, FreeBSD DTrace compilation or VM run validates these producers yet.
