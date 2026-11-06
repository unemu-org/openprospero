# S32 M2t-3: supervisor validation record

Latest follow-up, 2026-11-06: the `20261106-160026` gate reported **407/410**.
Its CPUID failure is a native child **mutex WAIT (17)**, not an exit-word wake.
The unique 816-byte join boundary is repaired and the fixture now checks kernel
thread termination before joining. All three saved CPU payloads pass, but the
unchanged saved full differential still fails on that mutex call; the permitted
wake-only normalization cannot turn it green. See the latest-gate section below.
No build or VM rerun validates the changed fixture yet.

Historical baseline: the earlier supplied supervisor gate reported **404/410 checks
passed**, with all six M2t-3 differentials failing at stdout record extraction.
H repaired the validators and replayed that saved evidence: the three lazy
modes now pass, while time, MXCSR and CPUID retain substantive differential or
reference failures described below. The subsequent diagnosis repairs the
CPUID reference comparison, and supervisor-authorized reuse of V6d makes saved
MXCSR replay pass. Saved time/CPUID still fail on their old retry/polling
sequences; their deterministic source protocols await a fresh gate. M2t-3
remains incomplete. H ran no new
kernel or VM-image build, VM, console session or `tools/check.sh`. Host checks
and offline log replay are distinguished below. No retail kernel was read.

## Scope and adopted decisions

The supervisor supplied O1 = FreeBSD process-birth base, O2 = adjacent
non-decrease with strict progress after a step, and O3 = O6 CPU base plus the
approved S24 leaf-1 identity overlay. These are the implemented policies, not
new console measurements. P's data also derives the extended signature from
the same QEMU configuration; both derived signature leaves remain explicitly
ASSUMED pending V. Existing M2t-1 TLS/thread regressions remain required.

| Packet / bead | Evidence required in V | Current evidence |
| --- | --- | --- |
| T / `op-xe1.26.5.3` | Eight static counter predicates; dynamic fixed PTC/F, size/read/errors, ordered handoffs, clock-15/libkernel intervals within 1 ms | Saved dynamic records pass; full translated syscall signature fails |
| F / `op-xe1.26.5.4` | Exact assembly MXCSR result; MXR1 defaults, original-libc binding, four numeric/control rows and restoration; separate N1 status observations | Saved full differential passes under N1 and existing V6d child-exit-word normalization |
| L / `op-xe1.26.5.6` | Own PRX metadata/pending slot; observe, forged EINVAL, real accepted guest RIP/translator host RIP, one import diagnostic and terminal SIGBUS/BUS_OBJERR | All three saved native/native/translated differentials pass after validator repairs; independent built-metadata review remains with supervisor |
| P / `op-xe1.26.5.11` | Full effective profile/startup correspondence; XCP3 parent/child IDs across live contexts and topology tails; eight-slot/reuse/inheritance host checks | After the named CPU comparison repair, all saved XCP3 records and native/native calibration pass; translated full signature still fails on polling sleeps |

H owns the shared build/registry/runner changes. Beads could not open the shared
Dolt lock (`openat LOCK: operation not permitted`); H did not claim, update or
close beads. The supervisor records status after V. Prototype work remains on
the spike branch; this note proposes no target-code readiness claim.

## Reproducible inputs

| Item | Value to preserve with V |
| --- | --- |
| Final integrated S32 commit | PENDING supervisor entry (H leaves edits uncommitted) |
| x86jit pin | `024003f296467c33c49412693cbfdaec3e4e8491` (`runtime/orbis-xlate/X86JIT_COMMIT`) |
| Embedded reference SHA-256 | `5b4d8de19de1981676fb39660425d72a000753bb1c6533763b0107675d386ed7` |
| Profile provenance | `runtime/orbis-xlate/profiles/reference.meta`, status `derived-assumed`; O6 capture plus S24 derivation, not a new effective capture |
| Requested effective CPU | Contents of `tools/qemu/amd64-cpu.txt` plus `,family=22,model=19,stepping=1` |
| Machine / accelerator / topology | `pc-q35-11.1` / amd64 TCG / 1 socket, 8 cores, 1 thread |
| Actual QEMU version and launch arguments | PENDING supervisor entry; profile records QEMU 11.1.2 |
| XCR0 | Reference `0x7`; actual match PENDING V |
| Private raw output location | `/Users/mikolajmikolajczyk/src/orbkit-dev/obj/check/20261106-150837/`; `orbis/{results.log,xlate-checks.log}` and top-level `orbis.log` were read in place |

A changed profile requires provenance review, a corrected embedded build and a
new serial V. There is no runtime host-snapshot fallback or post-run table fix.

## H host validation

The default Python 3.9 cannot import `tomllib`. Select the supported Python
3.14.7 on PATH, and run from `tests/orbis`, with scratch in
`/private/tmp/m2t3/H/`:

```sh
TMPDIR=/private/tmp/m2t3/H PYTHONDONTWRITEBYTECODE=1 \
  python3 -m unittest test_xlate_trace test_run test_sce_clock \
  test_sce_lazy_admission test_sysctl_sony
```

MEASURED: the final run passed **264 tests** in **178.946 seconds**, with no
skips, using Python 3.14.7. The private log is
`/private/tmp/m2t3/H/unittest-final.log`. Existing `dynlib_oracle.py` unclosed-file
ResourceWarnings remain non-fatal. Synthetic negative cases
include missing/truncated evidence, wrong original-libc binding, every numeric
control result, bad time scale/progress predicates and bounds, forged admission,
wrong CPU feature/identity bits, missing markers and exit 70. The runner itself
must preserve each failure. These tests do not calibrate native/translated VM
behavior or validate new image builds. The suite retains the existing M2t-1
own-fixture link checks; it does not build the new M2t-3 binaries or PRX.

The registry has 41 static fixtures and eight firmware checks (six binaries,
three lazy modes). The xlate group expects **54 checks**, including the two
M2t-1 regressions. There are ten xlate guest commands: smoke, static session,
and eight independent dynamic sessions. Each dynamic session has three legs,
300 seconds per leg, a 1140-second inner watchdog, and a 1260-second outer
budget. Missing firmware produces explicit skips and cannot pass required V.

## H validator repair and saved-log replay

MEASURED, 2026-11-06: every new image has an identical 841-byte module stdout
prefix in native1, native2 and translated. The binary fixture records are the
last stdout writes of 336, 312 and 816 bytes respectively. Lazy modes end in
three authored writes: the 206-byte state line, pending verification and the
mode-specific ending. The repair validates those final write sizes, every
successful stdout return and the total traced byte count before extracting the
record. It preserves the prefix verbatim in the calibrated signature. A
different prefix, untraced bytes, short/failed write, missing record or output
after the declared record fails. Original run evidence is not mutated.

Replay also exposed lazy validators that counted initialization's PRX loads
and unrelated 601 calls as fixture operations. They now identify the fixture
load by its live handle and complete successful output packet, and the forged
return by its OPLT admission. All initialization operations still participate
in the full signature. The saved `dmesg -a` capture contains each original
lazy diagnostic plus a timestamped syslog copy. The validator permits only an
exact matching mirrored set; missing originals, duplicate originals or copies,
and conflicting copies still fail. This retains the requirement for exactly
one original own-import miss and one matching context diagnostic.

Synthetic coverage exercises equal and differing prefixes in every leg of all
six checks, missing records behind a longer prefix with and without write
evidence, suffix writes, failed prefix writes, scoped lazy load/admission
evidence and exact diagnostic mirrors. Runner tests exercise the same verdicts
and require each failure to survive into the saved check results. The MXCSR
success report also reads its N1 bitmap from the extracted record.

The focused `test_xlate_trace.M2t3Trace` run passed **21 tests**. Repair-suite
command, from `tests/orbis` using Python 3.14.7:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest test_xlate_trace test_run
```

MEASURED: the repair suite passed **227 tests in 180.341 seconds**, with no
skips, on Python 3.14.7. Existing `dynlib_oracle.py` unclosed-file
ResourceWarnings remain non-fatal. An initial invocation selected system
Python 3.9 and failed import because `tomllib` is unavailable; the supported
interpreter was then explicitly placed first on PATH. `git diff --check` passed.

These are offline verdicts over the original three legs, not another VM gate.
The original gate remains a failed 404/410 run. Reclassifying three checks gives
51/54 xlate checks and 407/410 overall **only when combined with the unchanged
404 original passes**; neither count claims a fresh full-gate success. The
remaining failures were preserved, with no new masks or join normalization.
Both existing M2t-1 dynamic differentials were also replayed and remain green.

## Follow-up diagnosis of the three retained failures

READ/MEASURED, 2026-11-06: replayed the original `results.log` in place using
`xlate_trace._parse` and `sony_verdict`, and cross-checked the original failed
check headings and 404/410 summary in `xlate-checks.log` and `orbis.log`. Raw
evidence was not rewritten. Private diagnostic scripts/logs are under
`/private/tmp/m2t3-repair/`. No Sony bytes, addresses or disassembly are retained
here. No kernel, image or VM run, retail-kernel access, commit or push occurred.

**Time root cause:** the extra calls are guest `orbis_clock_gettime`, clock 15,
from the own fixture's bounded sampling retry loop. Main has eight clock calls
instead of six; child has two in all legs. In phase zero, the direct clock sample
is called twice and the libkernel process-time helper is called twice. Each
repeat uses the same buffer as its corresponding first attempt. The apparent
buffer difference at T0 record 1678 compares a direct-sample retry against the
next native helper sample. Aligning the repeated calls by their corresponding
buffer identities leaves the rest of the full per-thread signatures equal.
This is an analysis result, not a new validator exemption.

The production `sample()` retries only on a bracket wider than 1 ms. Native
phase-zero calls do not retry; translated direct/helper calls each retry once.
Cold translation latency is the cause supported by the source path and trace
ordering; the saved log does not contain per-instruction compilation brackets.
The kernel cannot prevent that user-space retry. The host regression in
`test_sce_clock.TimeWitness` injects a wide interval into the production
fixture. After the protocol repair below, all three paths make four calls
whether the first or second interval is wide; a later narrow but incorrect
clock value still fails. Successful output contains nine accepted intervals
under the unchanged 1 ms cap.
No clock-15/PTC scale error or register/buffer corruption is evidenced.

The translator also makes 10795 native `clock_gettime` calls in this time run.
They are already recorded separately under the FreeBSD provider, outside the
guest signature. The backend's compile-time accounting uses host `Instant`.
Those calls do not explain the two extra Orbis calls; changing trace attribution
would hide genuine guest activity. No attribution change was made.

**MXCSR root cause:** the extra syscall is `orbis_umtx_op`, operation WAIT,
successful with null timeout, on the created child's exit word. It occurs after
creation and before child `thr_exit`; the child exit destination matches the
wait destination. Native main sees the completed child without that wait;
translation reaches join while the child is still running. Removing that
single pair for diagnosis leaves every other syscall/return field equal.
Numeric/default/control/restoration records all pass under N1. This is a
scheduling-sensitive join path, with no evidence of a numeric or syscall-ABI
defect. The supervisor subsequently authorized reuse of the existing V6d rule
for this exact child-exit-word case, as described below.

**CPU root cause and implemented repair:** design section 4 explicitly chooses
immutable reference CPU data and relational IDs, rather than projecting the
native scheduler's CPU into translated contexts. The named rule
`reference-slot-topology-v1` is documented in `runtime/orbis-xlate/XI.md` and
reported by the validator. Native AUX/leaf-1/materialized B/1F IDs must agree
within each bracket. Native QEMU's in-range AMD topology reply must also agree
with that CPU, even with TopoExt disabled. Translated records must retain slots
0/1, with AMD overrides only if TopoExt is advertised; otherwise the captured
reference reply remains exact. Node and all non-ID fields remain exact. Absent
or redirected topology leaves remain reference replies. The rule validates
these relations before canonicalizing ID fields; it changes neither embedded
data nor runtime CPU policy. Synthetic tests cover all eight native slots,
incoherent IDs and every record word in all legs.

All saved CPU records now pass this policy, and native/native full calibration
passes. Full translated CPU comparison then exposes **one extra parent and 24
extra child `nanosleep` calls** from the own `wait_stage()` polling loop. These
were previously hidden by the earlier reference-validation failure. They remain
failures; no sleep mask or accepted stop was added. The protocol changes below
remove the sleeps at their source; original evidence is retained unchanged.

**Scope boundary:** a runtime change that suppresses these
guest retries or join waits would change execution scheduling or the required
identity TSC domain. The evidence does not justify such a semantic change.
The supervisor answered YES to deterministic fixture protocols while preserving
the 1 ms bound, completion checks and numeric records. No runtime code, CPU
profile, hash or x86jit pin changed.

## Authorized fixture protocols and offline verification

Time now takes exactly four samples for each of three kinds in all three
phases. An overwide bracket remains inconclusive; at least one narrow bracket
must exist for each kind/phase, and every narrow sample must satisfy its own
1 ms distance cap. The record retains the first accepted width/distance pair,
preserving the 42-u64 schema and all predicates. Success never shortens the
sampling loop. This makes 24 clock-15 calls (12 direct, 12 via the helper)
across the process, plus the existing three fixed progress sleeps. No retry
or sleep is hidden by the validator.

CPU handoffs now poll an acquire/release atomic stage without sleep syscalls.
The child stays live until the parent has captured its second sample; a failed
first child capture publishes a failure stage. A lost handoff remains bounded
by the existing session watchdog and fails rather than yielding passing output.
The four XCP3 samples, migration checks, completion result and marker remain.
Successful polling/capture work may vary without varying syscall counts.

All three images retain their original create/join and completion checks.
Their scheduling-dependent join uses **join-exit-word-wait-v6d**, with the same
proof requirements as M2t-1: one successful child creation, its nonzero exit-word
destination, one exact completed-state write by that child, and only successful
WAIT calls on that word for that child's TID with null timeout and unchanged
secondary return registers. Only a contiguous suffix before the authored
post-join boundary is folded: time's final-phase sysctl, MXCSR's first module
lookup proc-param call, or CPU's stdout record. M2t-1 retains its pre-marker
boundary. Mutexes, sleeps, errors, other words/children, timeouts, surrounding
calls and later waits remain exact. Raw events are never mutated. Negative
tests exercise these restrictions on all three images.

MEASURED: offline replay of all eight original dynamic sessions now passes
both M2t-1 regressions, MXCSR under N1/V6d, and all three lazy modes: **six pass,
two fail**. All saved CPU payloads and native/native calibration pass after the
AMD repair. Time's two old extra clock calls and CPU's old polling sleeps still
fail full comparison. New-source time/CPU behavior cannot be validated by
relabeling those saved runs. Combined only with the unchanged 404 original
passes, reconstructed counts are **52/54 xlate and 408/410 overall**; the actual
gate remains the failed original 404/410 run. Replay driver and public summaries:
`/private/tmp/m2t3-replay.py`, `/private/tmp/m2t3-protocol-replay.log`.

Host preparation for this repair uses Python 3.14.7 explicitly first on PATH:

```sh
PATH=/Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin:$PATH \
  PYTHONDONTWRITEBYTECODE=1 python3 -m unittest \
  test_xlate_trace test_run test_sce_clock
```

Run from `tests/orbis`: **241 tests passed in 247.322 seconds**, with no skips.
Existing `dynlib_oracle.py` unclosed-file ResourceWarnings remain non-fatal.
`git diff --check` passed. Log: `/private/tmp/m2t3-protocol-unittest.log`.
The focused M2t-3/TimeWitness
batch passed 27 tests. An initial focused invocation selected system Python 3.9
in that directory and failed import of `tomllib`; the explicit PATH above fixes
selection. FreeBSD-target `clang -fsyntax-only -ffreestanding -Wall -Wextra
-Werror` passes for both changed C fixtures. No runtime Rust code changed, so
cargo tests were not required. No kernel/image build or VM was run.

**VM rerun requirements:** use the unchanged serial V configuration below.
First establish startup/profile/XCR0 correspondence and all three CPU record
policies, including native per-CPU IDs and translated slots 0/1. Time must retain
its fixed PTC/F, nine valid brackets within 1 ms and ordered progress; MXCSR must
retain original-libc binding, defaults, completion and exact numeric/control
rows under N1. All three full syscall signatures must then pass under explicitly
approved fixture/comparison protocols, with no new global masks. A fortunate
single schedule is not evidence that the retry/join/polling problem is fixed.
Retain both M2t-1 regressions and all lazy modes and require all 54 xlate checks,
410/410 overall, no required skips and gate exit 0. This work has not run V.

## Latest-gate CPUID boundary and mutex diagnosis

READ/MEASURED, 2026-11-06, starting at `5d2d0f38` on `spike/s32-m2t3`:
the newest gate directory is
`/Users/mikolajmikolajczyk/src/orbkit-dev/obj/check/20261106-160026/orbis/`.
Both `results.log` and `xlate-checks.log` were replayed in place. They contain
identical parsed CPUID evidence. The full gate's recorded 407/410 result is
unchanged; no new gate, kernel/image build, console work or commit was run.

The boundary formerly chose the first stdout write after creation, including
module diagnostics. It now requires exactly one post-create stdout write of
816 bytes and never truncates multiple matching candidates to the first.
An intervening diagnostic still prevents folding a wait across it. Regression
tests cover diagnostics before/after waits, ambiguous record-sized writes,
native-only/translated-only child mutex waits, and unchanged raw evidence.

The child syscall in both native legs is `orbis_umtx_op`, selector **17**,
with zero value and auxiliary arguments, returning primary zero, errno zero
and preserved RDX. Its object differs from the child's `thr_exit` destination.
Selector 17 is `UMTX_OP_MUTEX_WAIT` in the
[FreeBSD ABI header](https://raw.githubusercontent.com/freebsd/freebsd-src/stable/15/sys/sys/umtx.h);
our `sce_umtx.c` validates a mutex prefix and forwards that selector unchanged.
This is neither selector 3/16 wake nor the parent's long-word WAIT (2).
All three parents issue one successful WAIT on their created child's exit word,
and all three children have the exact completed-state observation. Thus the
difference is not explained by a wake issued only when the parent is waiting.
After the existing V6d parent-wait normalization, T0 matches all 1663 records;
native child streams have four records and translation has two, differing only
by this mutex entry/return pair. Native/native full calibration passes, as do
all three CPU records, identities, RDX checks and exit statuses.

INFERENCE: concurrent parent join and child library teardown can contend for
the child thread's metadata lock; translation changes their relative progress.
The clean FreeBSD comparison has the same mechanism: join acquires the joinee
lock before its exit-word wait, while
[thread teardown acquires its own lock before `thr_exit`](https://raw.githubusercontent.com/freebsd/freebsd-src/releng/9.0/lib/libthr/thread/thr_exit.c),
as shown alongside
[the join source](https://raw.githubusercontent.com/freebsd/freebsd-src/releng/9.0/lib/libthr/thread/thr_join.c).
This comparison is not proof of Sony's internal branch. The saved syscall
trace observes neither the user-space mutex owner nor authored capture/return
boundaries; it cannot conclusively locate the wait within library startup or
teardown, or prove that it actually slept. No cross-thread timestamp ordering
or retail-kernel analysis is used to fill that evidence gap.

The fixture retains both live contexts, four samples, original-libkernel
create/exit/join and the exact join return-value check. The child now publishes
its `thr_self` TID and a final work-complete handoff before returning. The parent
waits for that handoff, makes one fixed one-second `nanosleep`, then requires
signal-zero `orbis_thr_kill` on that TID to return **ESRCH** before joining.
This kernel check, not elapsed time, prevents successful runs from joining a
live child. A still-live child, interrupted/failed sleep, unexpected probe
result or child failure exits without a passing record. There is no polling
syscall loop, variable retry count or new normalization. Stage polling remains
acquire/release only. The new exit precondition removes concurrent join/exit
lock access; absence of any separate library startup contention awaits V.

Offline replay reports **7/8 dynamic differentials passing** from each log
source. All three saved CPU payloads and native/native calibration pass; the
full CPU differential deliberately retains its mutex mismatch. These logs
predate the new exit precondition. Making that old full comparison pass would
require accepting a mutex form outside the user's exit-word-wake-only condition,
or altering evidence. Neither was done. The requested all-three-leg full pass
therefore remains unfulfilled and requires new fixture evidence from a future
supervisor gate. No new VM was run for this follow-up.

Python 3.14.7 was explicitly first on PATH. From `tests/orbis`,
`PYTHONDONTWRITEBYTECODE=1 python3 -m unittest test_xlate_trace test_run`
passed **233 tests in 187.552 seconds**, no skips; the focused M2t-3 class
passed **27 tests**. Existing `dynlib_oracle.py` unclosed-file ResourceWarnings
remain non-fatal. The changed C fixture passed FreeBSD-target syntax checking:
`clang -target x86_64-unknown-freebsd -fsyntax-only -ffreestanding -Wall -Wextra -Werror`.
This does not execute the new fixture. `git diff --check` passed. Read-only
replay driver/results and suite output are private:
`/private/tmp/m2t3-cpuid-{replay.py,replay.log,unittest.log}`.
Beads claim failed on the sandbox-denied shared Dolt lock; no bead was closed.

## One serial supervisor step V

Additional CPU-policy worker validation (2026-11-06): Python **3.14.7** was
explicitly placed first on PATH. The five-module command from H host validation
reported **273 tests passing in 200.946 s**; concurrent fixture/join edits
overlapped that run. A subsequent combined-workspace run of
`python3 -m unittest test_sce_clock test_xlate_trace.M2t3Trace` passed **35 tests
in 5.136 s**. An isolated unittest using the original branch-HEAD time fixture
and authored host doubles passed **3 tests**, reproducing one call with a narrow
interval versus two with a wide first interval on each sampling path. These
checks distinguish the old saved retry protocol from the changed fixed-work
fixture; neither is a VM measurement. Scratch/logs are under
`/private/tmp/m2t3-repair/`, including `root-final-focused.log` and
`root-replay.log`. Existing unclosed-file ResourceWarnings remain non-fatal.

Portable runtime CPU regressions passed **15 tests** with
`RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m2t3/P/target cargo test --offline -p orbis-xlate --lib cpu::tests`,
from `runtime/orbis-xlate`. The first attempt was blocked by sandbox-denied
sccache; disabling that wrapper allowed the tests to run. No runtime source or
profile changed. `git diff --check` passed. No Beads claim/update was possible
because of the shared Dolt lock; no bead was closed and no commit was made.

First run the design's focused Python/C/Rust preparation batch serially,
including the existing seed/inheritance and XI admission regressions. Record
commands, counts and failures here: PENDING supervisor entry.

With the owner's existing private firmware/title variables retained, run this
exact full gate from the repository root. No other build/gate/VM runs alongside
it; no preliminary xlate-only boot, arm64/Legion run or C1 sampling is included.

```sh
CPU="$(cat tools/qemu/amd64-cpu.txt),family=22,model=19,stepping=1" \
ACCEL=tcg SMP=8,sockets=1,cores=8,threads=1 OP_TITLE_REQUIRED=1 \
  tools/check.sh all
```

The runtime's first translated startup checks actual normalized host identity
and XCR0 against the full embedded reference before guest execution. Retain
that proof, then static rungs, dynamic time/MXCSR/CPU, lazy observe/forged/real,
and both slice-1 regressions. Each dynamic image/mode requires native/native
calibration before translated comparison. The full native gate remains required.

| V result | Supervisor entry |
| --- | --- |
| Gate command / log directory / start-end | Supplied gate at private path above; exact launch/configuration and end time remain for supervisor entry |
| Source/pin/profile/configuration correspondence | PENDING |
| Full gate exit status | Failed: original 404/410 summary; numeric shell status not supplied; require 0 for completion |
| Required skips / unexplained divergences / accepted stops | Two saved M2t-3 differentials still fail; their repaired source protocols await V; no additional accepted stop |
| All 54 xlate checks | Original 48/54; saved-log replay repairs four verdicts, leaving old time/CPUID sequences failing |
| Native gate and original title/firmware requirements | Other 404 checks passed in the supplied run; not rerun by H |

## Per-fixture results to fill after V

Record reviewed relations and counts here; do not paste raw VM addresses,
firmware output, syscall dumps or Sony diagnostics.

| Fixture / mode | Native/native calibration | Translated verdict / evidence | Failure or retained limit |
| --- | --- | --- | --- |
| Existing 41 static fixtures, including eight-word `xlate_rdtsc` and unchanged MXCSR | Original gate PASS | Original gate PASS; not rerun by H | Saved-log repair does not change their validators |
| `xlate_lk_time` | PASS | Saved full signature still FAIL; TIME3T predicates pass in all legs. Maximum bracket widths native1/native2/translated: 69000/131000/254001 ns; all distances zero | Original retry pairs caused apparent buffer mismatch; after V6d, 1729 versus 1725 T0 records. Next V expects four samples/kind/phase, 24 clock calls total, unchanged 1 ms cap and full equality under V6d |
| `xlate_lk_mxcsr` | PASS | PASS full saved replay with V6d; defaults/binding/numeric pairs/control/restoration pass in all legs | Created-child exit-word wait only; normalized T0 signatures both 1707 records. N1 PS4 match bitmaps 5/5/0. Next V expects the same full pass under N1/V6d; source unchanged |
| `xlate_lk_cpuid` | PASS after `reference-slot-topology-v1` repair | Native and translated XCP3 records pass their respective reference/ID relations; saved full signature FAIL | Old polling adds one parent and 24 child sleeps. Next V expects zero stage-poll sleeps, four coherent samples with native assigned IDs / translated slots 0/1, completion and full equality under V6d |
| `xlate_lk_lazy observe` | PASS | PASS full differential; pending slot; no OPLT, diagnostic or signal; exit 0 | No resolver-success claim |
| `xlate_lk_lazy forged` | PASS | PASS full differential; one OPLT, wrong guest RIP, EINVAL, unchanged pending slot, no diagnostic/signal; exit 0 | No forged admission accepted |
| `xlate_lk_lazy real` | PASS | PASS full differential; accepted guest continuation and host translator-text relations, one original own-import miss/context pair, terminal SIGBUS/BUS_OBJERR at owned stub; all statuses 138 | 138 = 128 + SIGBUS(10) is the designed result, with signal/code/trap 10/3/9 and no resumed guest execution |
| `xlate_lk_empty` | PASS | PASS saved-log replay of full original-libkernel-to-main signature | Existing RDX/identity rules |
| `xlate_lk_thr` | PASS | PASS saved-log replay of full TLS/create/join/THR_PREPARE/ADOPT signature | Existing V6d join normalization only |

The remaining saved timing/scheduling divergences are diagnosed above. CPU
reference calibration is repaired; source protocol changes require fresh V.
Lazy observe/forged/real and both M2t-1 images should retain their saved passing
verdicts in that gate; static fixtures are unchanged. This repair introduces no
broader equivalence rule or profile change.
Exit 70 is failure. No new accepted stop, global syscall/address/RDX/wait/signal
mask, CPUID bit lowering or unconditional join normalization is authorized.

## V result (supervisor, 2026-11-06)

MEASURED. The required serial full gate passed on the fourth run of the day:
`tools/check.sh all` with `CPU="$(cat tools/qemu/amd64-cpu.txt),family=22,model=19,stepping=1"`,
`ACCEL=tcg`, `SMP=8,sockets=1,cores=8,threads=1`, `OP_TITLE_REQUIRED=1` and the
owner's `OP_PS4_FW` / `ORBIS_KIT_DIR`, on source commit `76b4ff15`
(spike/s32-m2t3), x86jit pin `024003f`, QEMU 11.1.2, machine `pc-q35-11.1`.
Exit status 0; **410/410** checks passed, no skips; all 54 S32 checks passed,
including every M2t-3 differential (time, MXCSR, CPUID, lazy observe, forged,
real) and both M2t-1 regressions. Private log directory:
`obj/check/20261106-162940/`.

The three earlier runs that day failed and drove these repairs, in order:
the lazy provider had no PLT (orbis-elf requires DT_PLTGOT); host CPU
validation compared per-CPU identity in leaf 0x8000001e; the Sony sysctl
contract still expected `kern.proc.ptc` to be unknown; validators required the
fixture record to be the whole stdout although original modules print a
calibrated prefix; the time fixture retried by speed; the CPUID fixture polled
with sleeps and its child raced libkernel's join lock (a mutex wait, not an
exit-word wake), now avoided by letting the child exit before the join. One
unrelated netcheck failure in the third run is tracked as a timing flake
(op-c1b). The PENDING entries above are superseded by this section.

## Retained oracle limits and interpretation

N1 excludes fresh arithmetic sticky-status equivalence and unmasked SIMD
exceptions. MXR1 retains sticky bits privately and checks the bitmap against
those raw observations, reporting N1 explicitly; only that named observation
is excluded from cross-leg equality. Main/child defaults, controls, restored
state, parse completion and numerical results remain exact. No exact full t1
or x87-equivalence claim follows.

N2 hole/band data-access gaps and N6 host fault-state limitations from XI.md
remain. N3 topology inputs above 255 retain the fixed captured invalid reply.
N4 is an amd64 identity TSC domain with modeled CPU-slot AUX; arm64 scaling and
metadata remain future work. N5 random-instruction/entropy limits remain;
RDRAND exhaustion stays inconclusive and cannot pass. N7 and the other named
XI.md limitations remain unchanged. A passing prototype oracle does not meet
the target-code Definition of Done. C1 remains parked at M10.

## Proposed dated amendment text (supervisor only; conditional on V)

> 2026-11-06, S32 M2t-3: adopt the FreeBSD process-birth timestamp projected
> once into the native VM TSC domain as PTC; clock 15 and libkernel process-time
> use the same fixed base and reported frequency. Counter conformance requires
> non-decreasing ordered adjacent reads and strict progress after a counter
> step, allowing equality on dense TCG reads. The effective amd64 oracle CPU is
> the O6 base with the approved S24 identity overlay, embedded as hashed,
> provenance-labelled data and checked against the actual VM at startup.
> Execution contexts retain stable modeled slots modulo eight, consistently
> reflected in leaf 1, materialized topology and RDTSCP AUX. M2t default-state
> and numeric MXCSR controls are validated through original libc under N1;
> fresh sticky status remains a separately reported limitation. Lazy 601 proves
> owned-stub admission by guest RIP, forged rejection and exact terminal
> SIGBUS/BUS_OBJERR, without claiming a successful late resolver. After the
> recorded full required serial gate passes, the four functional prototype
> items may be recorded complete, retaining the named oracle limits and
> target-code review requirement.

This is proposed wording for supervisor reconciliation of the research
milestone and relevant architecture/ADR text. H did not edit those protected
files and does not assert the conditional result before V.
