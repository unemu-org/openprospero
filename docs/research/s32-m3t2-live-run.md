# S32 M3t-2 live run: cycle 1

2026-11-07, `spike/s32-m3t2`, inspected HEAD `60b5d2ee` (H packet and
M3t-1 host-test hygiene integrated; `b3df561e` is an ancestor). This is a source/host-test repair of the
supervisor's first run, not a new VM measurement. No build, VM, commit, pin
change, retail kernel analysis, or architecture/ADR edit was performed.

Evidence was read in place from the supervisor's private
`obj/check/20261107-084213/orbis/xlate-checks.log`. Raw captures, stdout bytes,
addresses, and binaries remain private. The design and Q ledger are the
supervisor's private S32 M3t-2 slice and `m3t2-Q/ledger.md`; packet H's public
handoff is [tests/orbis/m3t2/README.md](../../tests/orbis/m3t2/README.md).

## First-run evidence

All 14 legs emitted `M3T2-COUNT`; all 14 trailers report cleanup 0 and tracer
0. The received record counts equal their seals even in captures with drops:
the seal does not excuse DTrace drop diagnostics. There is no evidence here
of a missing END probe, failed attach/compiler, tracer kill, or failed cleanup.

The runner emits trace (including the seal), then DTrace stderr, then encoded
stdout and the status trailer. Every leg's stderr contains the exact notices
`dtrace: buffer size lowered to 2m` and
`dtrace: aggregation size lowered to 2m`. The parser instead expects the seal
immediately before stdout. It therefore reports "missing trace seal" on
zero-guest-status legs, before it can distinguish harmless resizing notices
from fatal drops. On nonzero-guest-status legs it stops even earlier at the
generic status/cleanup error.

The trace also contains empty `printa` aggregation separators, both immediately
after the seal and interleaved with the final CPU-buffer rows. For example,
native REP has a separator at line 62018, the seal at 62028, another separator
at 62029 and the two notices at 62030–62031. Handling only the notices still
fails. Ignoring empty framing lines preserves count/ordinal/drop checks.

| Image | Native guest status / drops | Interpreter guest status / drops |
|---|---:|---:|
| exact | 2 / 21,430 | 70 / 95,900 |
| REP | 0 / 0 | 0 / 2,941 |
| wait | 1 / 0 | 1 / 0 |
| exact public | 2 / 11,486 | 70 / 106,249 |
| REP public | 0 / 0 | 0 / 1,269 |
| wait public | 139 / 0 | 139 / 1,494 |
| original core | 0 / 14,349 | 0 / 405,134 |

For reproducible private inspection, header/seal/trailer line numbers are:

| Image | Native | Interpreter |
|---|---|---|
| exact | 3 / 20588 / 20600 | 20606 / 61519 / 61539 |
| REP | 61545 / 62028 / 62033 | 62039 / 69899 / 69905 |
| wait | 69911 / 69935 / 69940 | 69946 / 70488 / 70493 |
| exact public | 70499 / 101028 / 101039 | 101045 / 142097 / 142119 |
| REP public | 142125 / 142608 / 142613 | 142619 / 149412 / 149419 |
| wait public | 149425 / 149428 / 149433 | 149439 / 153688 / 153695 |
| original core | 153701 / 181104 / 181115 | 181121 / 339406 / 339466 |

The native exact legs report both ES-case assertion failures; interpreter
exact completes ES-clear then exits 70 during ES-set. Raw wait completes
masked-read then reports setup failure for sigsuspend-mask in both tiers.
Public wait exits 139 after masked-read begins in both tiers. Those are real
guest failures in the saved run, not explained away by the observer repair.
Both original core legs and all REP legs report their authored assertions
complete. Dropped captures cannot establish complete kernel/runtime evidence.

## Repair and validation record

The repairs are confined to H's observer generator, generated D, decoder,
host mutation tests and handoff documentation:

- Parse the observed separators and two exact informational notices while
  retaining raw stderr privately. Unknown notices/errors/drops remain fatal.
  Report guest, cleanup and tracer failures separately, including concurrent
  guest failure and drop diagnoses.
- Request the actual 2 MiB per-CPU buffer and 128 KiB for the single scalar
  aggregation, with 100 Hz switching/draining. The old request for 16 MiB was
  capped to 2 MiB and did not prevent burst loss. This reduces the interval
  over which full-state records accumulate; it is a source repair awaiting
  fresh live evidence, not a claim that the next run will be drop-free.
- Bind successful633 to its actual call, ECANCELED85 cancel and successful
  result. Validate subsequent authored translated target progress for this
  release. Owner-exit cancellation also uses ECANCELED, so that code alone
  cannot identify normal release. Native guest assertions and original core's
  immediate-re-suspension allowance remain as documented in H.
- Track every REPORT17/CHECKPOINT transaction, including req0. K emits no
  enter probe for the idle path, so its return references the current REPORT17
  boundary; publication clears the previous accepted-request reference.
  Accepted wait-loop probes must match this invocation and return epoch,
  request and owner. Missing, stale, duplicated or protocol-error returns fail;
  no engine/entry/handler execution is allowed before a successful return.
  EINTR may only lead to a new attempt and successful return before execution.
- Allow634 from any thread in the captured process, preserving original632
  ownership. Bind each copy to its actual caller's634 and matching result,
  target, request, ready snapshot and rc, including EFAULT. Frozen bytes and
  successful-copy/sample requirements are unchanged.
- Recognize only the exact original core lifecycle announcement, once, without
  parsing it as a versioned fixture marker or supplying evidence from it.
  Altered/duplicate announcements fail and M3t-3 still blocks full acceptance.

Source evidence: `sce_thread_suspend.c` normal633 calls `sce_suspend_cancel`
with ECANCELED then returns success; owner cleanup uses the same request error.
Its634 path finds the target in the caller's process and does not require the
original suspender. CHECKPOINT's accepted enter probe is inside its request
wait loop, whereas the final return probe also runs with generation0.
`run.rs` publishes REPORT17 immediately before each checkpoint attempt and
retries only EINTR before execution. `thread_suspend.c` emits the exact
unversioned lifecycle announcement after the core cells.

Read-only replay of the unchanged saved native REP and REP-public captures
now reports **core evidence valid (30 requests)** for each. The overall result
remains false with all xj-ir6.18 compiled cells, xj-ir6.19 compile deferral and
M3t-3 lifecycle dependencies intact. No dropped capture is promoted.

Beads tracking is unavailable in this sandbox: `bd search M3t` and the attempted
cycle-1 bug creation fail to open
the shared Dolt database with `openat LOCK: operation not permitted` (the
workspace gate lock is also denied). No beads were closed or remotely synced.

Host verification used Python3.14.7 first on PATH with bytecode writes disabled:

```sh
export PATH="/Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin:$PATH"
export PYTHONDONTWRITEBYTECODE=1
(cd tests/orbis && python3 -m unittest \
  test_m3t2_observer test_m3t2_fixtures test_m3t1_witnesses \
  test_thread_suspend test_thread_suspend_xi test_xi_decode test_xi_m3_report \
  test_xlate_trace.XlateTrace test_xlate_trace.XlateLints test_xlate_trace.M3Integrity)
```

The 163-test sweep ran in 183.974s: 162 passed; the pre-existing
`test_churn_sampler_uses_each_checkpoint_and_the_run_pid` failed because its
host stand-in sampled once instead of three times during three 0.2-second
stdout intervals. That test uses timed host shell mocks in unchanged
M3t-1 infrastructure, not M3t-2. A focused rerun of that exact test and all18
M3t-2 observer tests passed (19 tests, 1.607s), including the final checkpoint
mutations. No unrelated sampler change was made. The broad sweep also reported
an existing ResourceWarning for an unclosed file in `build.py:553`.

Mutation coverage includes missing continuation after ECANCELED normal release;
wrong633 operation/request/result; req0 and nonzero checkpoint error, missing,
stale, mismatched and replayed returns; engine/entry/handler execution before
return; EINTR without successful retry; repeated kernel wait-loop observations;
second-caller634 with duplicate suspend rejection, wrong caller/target/request,
missing copy or mismatched result/EFAULT; exact versus altered/duplicate/wrong
image lifecycle announcements; harmless resizing/separators versus fatal
diagnostics, statuses, count loss and missing seals. Native/interpreter core
synthetics, shuffled CPU records, producer byte order/declarations/provider
allowlist, fixture plumbing, bounded cleanup and existing kernel report adapter
checks remain covered. Generated D equals its generator; shell syntax checks
and `git diff --check` pass. Host adapter tests are not FreeBSD D/live validation.

## Expected next supervisor run

Re-stage the changed observer and decoder together and record the source/hash
manifest as in H's handoff. On the next authorized serial
`tools/check.sh orbis --only m3t2`, no leg should fail merely because of the
observed empty separators or exact resizing notices. A drop, missing record,
bad/missing checkpoint return, failed cleanup or nonzero tracer/guest status
must still fail with its actual category. Confirm zero drop diagnostics under
the new draining rate; no host test establishes FreeBSD D compilation or
loss-free live tracing. Latency still needs the separate sensitivity pass.

The first run's guest failures remain unresolved: native exact assertion
failures, interpreter exact exit70 during ES-set, raw wait sigsuspend setup
failure, and public wait exit139 after masked-read begin. Investigate these
separately using private evidence; an observer-only repair cannot claim they
are fixed. Preserve all fixture assertions/sample floors. The native REP
offline recovery is the demonstrated result; interpreter/core acceptance
requires fresh complete evidence. Compiled/deferral cells remain NOT EXERCISED
and full original-suite acceptance remains BLOCKED by M3t-3.

## Cycle 2: second-run diagnosis and source repairs

2026-11-07, `spike/s32-m3t2`, starting HEAD `922ea74b`. Evidence was read in
place from private `obj/check/20261107-092358/orbis/xlate-checks.log`, its
`console.log`, and the authored fixture objects/ELFs in that run directory.
The SDK converter's Python source and private `m3t2-Q/ledger.md` were also
read. No private capture, binary, address, FP payload or Sony bytes were copied
into the repository. No retail kernel was read or analyzed. No kernel/image
build, VM, commit, push, pin/patch edit or architecture/ADR edit was performed.
Syscall table regeneration is source generation, not a kernel build.

Framing is repaired: every leg has its seal, matching received record count,
cleanup0 and tracer0. Only the interpreter original core leg has drops.
The native original core's2453 accepted requests and the two native REP legs'
30 accepted requests each provide independent native632/633/634 regression
evidence; they do not establish exact-state calibration or translated success.

| Failure | Private evidence anchors (line numbers in `xlate-checks.log`) | Cause and repair |
|---|---|---|
| Native exact, status2 | Header3; seal42018; trailer42021. Both ES markers fail after continuation. 2000 admissions/readiness/cancels,14000 calls/results,8000 copies, zero drops. | Both1000-cycle transaction sequences reach continuation. The source-derived cause is the final oracle comparing a directly injected legacy FNSTENV environment through native wide XSAVE/restore without ordinary-scheduling calibration. Calibrate through one blocking syscall before installing the measured ES mode; retain the full continuation comparison and report named subfailures. See the confidence limit below. |
| Native exact-public, status2 | Header137517; seal179532; trailer179535; identical2000/14000/8000 counts and final failures. | Same shared fixture/oracle defect and repair; public handle wrappers remain unchanged. |
| Native raw wait, status1 | Header136956; trailer136983. Masked-read passes; sigsuspend-mask begins then setup fails. Interpreter entry341 at137428 is followed by completion RAX78/CF1 at137430. | The actual Orbis table labels341 `nosys`; the fixture's expected active wait never exists. Enable the native FreeBSD `sys_sigsuspend` entry with its real mask argument and regenerate syscall names/header/sysent/systrace arguments. The normal-entry snapshot and original-mask oracle are retained; no sleep/retry substitutes for341. |
| Native wait-public, status139 | Header277666; trailer277672; only launch exec is captured. Interpreter corroboration: entry42 at282571, leave282572, then host fault/return282577–282578 and fault image282579. | The fault is a write to authored `child_done`, at the first store in `sf_spawn`. That symbol is within the original linked ELF's LOAD but outside the converted image's mapped pages. The SDK converter sums NOBITS section sizes, omitting the hole before16KiB-aligned BSS. Use ordinary16-byte altstack alignment (the API has no page-alignment requirement), plus a conversion-time linked-LOAD coverage guard for all M3t-2 public fixtures. The unchanged wait image fails that guard; exact/REP pass. No Sony module or SDK output is patched. |
| Interpreter exact and exact-public, status70 | Fault images127417 and269816; console lines229 and254 report EXIT kind4/detail16. The raw authored image resolves the captured RIP to the second FLDENV. ES-clear passes1000 cycles; ES-set never admits a request. | This is architectural #MF, **not** any private runtime protocol-stop code. The fixture installs an unmasked pending x87 exception and then executes another waiting FLDENV. Install ES-set only once after calibration and the last waiting x87 instruction; supply consistent B/ES/IE bits. The measured loop, FP/YMM/FS/GS and continuation assertions remain strict. Capture EXIT reasons independently of rate-limited console logging; only known protocol names/vectors reach public diagnostics. |
| Interpreter raw REP, negative/overflow evidence | Header127925; seal136947; trailer136950. All guest assertions pass;9020 records; zero drops. Opaque registration epochs have bit63 set. | D's signed decimal formatting renders valid uint64 epochs negative. Emit unsigned scalar fields with explicit uint64 casts. Keep native sigreturn's EJUSTRETURN signed and keep parser negative/overflow rejection; unchanged old signed captures are not promoted or reinterpreted. |
| Interpreter REP-public, wrong causal after | Header270320; seal277657; trailer277660;7335 rows,30 admitted requests,30 notifications and successful host returns, zero drops. First target notification/hostreturn ordinals13/14 lead to boundary15/checkpoint16; its stale engine reference is ordinal5, with no host-return reference. | Runtime dispatch skipped REPORT13 on `Exit::Interrupted` (and CodeSpaceExhausted), so REPORT17 pointed to an old syscall exit. Publish actual retained CpuState and REPORT13 after those normal returns, before draining/checkpointing. Preserve notification→successful hostreturn→actual engine return→REPORT17→checkpoint/ready checks. The unchanged public capture still fails for its missing event. A separate direct-checkpoint path is validated without inventing a notification; any old host return must provably precede admission, and removing a required notify still fails. |
| Interpreter original core, DTrace drops/errors | Header324350; seal627286; diagnostics627288–627337; trailer627339. Guest core assertions pass;302934 received/sealed rows, but110746 dropped records. | Full-state probes during unchanged GC/EVF stress overrun2MiB per-CPU buffers. For this leg alone request16MiB/CPU, temporarily set FreeBSD's `kern.dtrace.bufsize_max` fraction denominator to8, and restore its original value during cleanup. Use manual resizing: inability to allocate is fatal instead of silently reducing the buffer. Other legs keep2MiB; all retain100Hz draining, full snapshots and unchanged stress counts. Drops remain fatal regardless of seal equality. Loss-free operation is not established by host tests. |

### Exact-state calibration and confidence

The old native captures do not contain final FNSTENV buffers or individual
continuation predicate results. Their counts establish completed transactions,
but cannot alone exclude an in-memory assertion failing on the final iteration;
native wide-save loss of ES-clear latent pointers/legacy selectors is the
source-derived explanation, not a directly measured final byte difference.
The next run must confirm it. The fixture now reports `gpr-fail`, `fp-fail`,
`env-fail`, `bases-fail` or `ymm-fail` if any continuation predicate fails,
as well as its final failing result. Calibration syscall failure also fails
the environment predicate.

The native exception is explicit: only native exact/raw-public commands receive
`native-calibration`. Its ordinary-scheduling baseline is taken before any632;
no634 bytes are imported or used to reconstruct expected execution. Native
wide-save representational limits from Q section8 are thus distinguished from
changes introduced by suspension. Both native modes still compare all28
continuation environment bytes against that measured baseline, and ES-set
uses authored nonzero pointers. Translated legs announce `latent-required`
and additionally require that the ordinary syscall retained the entire
authored latent environment. H rejects a translated capture announcing the
native mode. Calibration cannot hide a translated latent-state regression.
Feature/per-cell `latent-retained` or `latent-calibrated` markers describe the
baseline; they never supply kernel/runtime or executed-tier evidence.

No native632/633/634 lifetime policy was changed. The new341 entry uses the
existing native syscall and existing original-entry/mask handling, consistent
with Q sections4–5. No syscall wake/abort, checkpoint FP import, public
handle/TID cast, shortened stress count or relaxed copyout/snapshot check was
introduced. Full original-suite acceptance remains BLOCKED by M3t-3, with all
xj-ir6.18 compiled cells and xj-ir6.19 compile deferral NOT EXERCISED.

### Host validation and limitations

Python3.14.7, bytecode writes disabled, from `tests/orbis`:

```sh
python3 -m unittest test_m3t2_observer test_m3t2_fixtures
python3 -m unittest test_thread_suspend test_thread_suspend_xi test_xi_decode \
  test_xi_m3_report test_m3t1_witnesses test_xlate_trace.XlateTrace \
  test_xlate_trace.XlateLints test_xlate_trace.M3Integrity
```

The focused M3t-2 suite passes29 tests; the broader sweep passes137 tests in
170.492s. Coverage includes actual strict C oracle mutations (all28
continuation environment bytes, failure of calibration, native versus
translated retention), raw/public C syntax and assembly parsing, high-bit
unsigned epochs with continued negative/overflow rejection, missing required
notification, direct checkpoint causality/latency, sanitized runtime-stop
diagnostics, BSS conversion coverage and restoration of the tracing cap.
Existing production kernel adapters and mutation tests remain green. The
broader sweep reports the pre-existing unclosed-file ResourceWarning in
`build.py`'s native debugger-image helper.

From `runtime/orbis-xlate`:

```sh
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/openprospero-m3t2-k-cargo \
  cargo test --offline --workspace --quiet
```

All145 Cargo tests pass (9 c1gate,23 c1run,110 runtime,2 ABI and1 C/Rust layout
probe). The new regression executes a real engine interruption, observes its
synchronous ASYNC report before the next checkpoint, compares GPR/PC/FP/YMM
publication, and checks guest progress plus retained latent state. The first
Cargo attempt was blocked by `sccache: Operation not permitted`; clearing
`RUSTC_WRAPPER` resolves that host restriction. Four existing engine libc-symbol
signature warnings remain. No engine/pin files were edited.

Read-only replay still finds both unchanged native REP captures core-valid
at30 requests each. The public REP interpreter's missing-engine evidence and
the dropped original capture remain failures. The new conversion guard rejects
the original public-wait artifact. Generated D matches its generator;
shell syntax and `git diff --check` pass. None of these checks establishes
FreeBSD D compilation, actual341 signal scheduling, native exact continuation
or successful loss-free live tracing after the changes.

Beads remains unavailable: `bd prime` and `bd search M3t` encounter
`openat LOCK: operation not permitted` in the shared Dolt database, with the
workspace gate also denied. No beads were closed or remotely synced.

### Expected next supervisor run

Re-stage the regenerated syscall tables, runtime, authored raw/public fixtures,
observer and decoder together; bind all hashes and the dirty source patch.
Native calibration comes first. Both native exact modes should complete1000
cycles without a continuation failure; if one fails, its named component is
now mandatory evidence. Native raw/public wait should reach confirmed active341
and active-handler cells, with original-mask/altstack, held completion and
successful/rejected417 assertions intact. Public conversion must pass the new
coverage guard before a VM image is staged.

Interpreter exact should reach ES-set without #MF; both REP legs should carry
unsigned epochs and a new actual engine-return row after each suspension
notification/hostreturn. The old public REP capture cannot prove that repair.
The original interpreter leg must allocate the requested16MiB buffers, finish
all authored stress and report zero drops/errors, exact count/ordinals, bounded
cleanup and restoration of the tracing-memory cap. A drop or failed allocation
still blocks acceptance. Latency sensitivity, controlled race drivers, compiled
execution/deferral and M3t-3 remain separate unestablished obligations.

This is the second bounded repair cycle under Q's O6. Any remaining identified
blocker after the supervisor's next measurement needs owner review; this note
does not authorize a third repair/run cycle or claim a VM pass.

## Image-build repair: remaining public BSS alignment hole

2026-11-07, starting HEAD `68c05741`. The supervisor's private
`obj/check/20261107-103420/mkimage.log` stops in
`build_m3t2_suspend_fixtures` at the strict linked-LOAD coverage guard.
Independent host builds of all four public fixtures identify
`xlate_suspend_races_public` as the remaining failure. Exact, REP and wait
public conversions already pass at this HEAD; cycle 2's altstack repair did
fix wait. The shared support unit's page-aligned `child_stack` is excluded
from public builds by `#ifndef IPMI_PUBLIC_ENTRY`.

The race fixture's `owner_stack` is still present in the public build because
its requester uses raw `thr_new`. Its 16 KiB alignment raises the output
`.bss` alignment and opens the same kind of hole. Change only that stack's
alignment to 16 bytes, sufficient for the amd64 ABI. Its 65,536-byte capacity,
thread creation, lifetime driver, public wrappers and all assertions remain
intact. Both raw and public variants use the revised declaration. No SDK
source or generated SDK output is patched; `check_public_load_coverage` is
unchanged.

### Bug report for the orbsdk owner

**Location:** orbsdk `tools/orbis-elf.py`, function `make_oelf` (definition
at line 658 in the inspected checkout), NOBITS accumulation at lines 705–711
and `out_data.memsz` assignment at line 722. Locally this is
`~/src/orbis-ports/orbsdk/tools/orbis-elf.py`.

**Defect:** the converter is not a relinker: it retains section virtual
addresses, symbol values and code/data references. After moving the writable
LOAD start past the GOT page into `PT_SCE_RELRO`, it computes
`out_data.memsz = out_data.filesz + align(bss, 16)`, where `bss` is the sum
of allocated, non-TLS `SHT_NOBITS` section sizes in the original data LOAD.
An alignment gap between the end of file-backed data and the first NOBITS
section is outside those section sizes. The sum therefore loses that gap
while retaining addresses that require it. The same sum cannot represent
gaps between separate qualifying NOBITS sections either.

**Reproduced failing layout:** link the unmodified HEAD fixture
`xlate_suspend_races_public` using the SDK CRT, import stubs and `orbis.ld`,
as `build_orbsdk_image` does. Relative to the converted writable LOAD start,
the 80-byte `.data.sce_process_param` ends at offset 80, and the 16 KiB-aligned
`.bss` starts at offset 16,384 with size 98,392. The gap is 16,304 bytes.
The input data LOAD has `p_filesz = 16,464`, `p_memsz = 131,160`; splitting
off the GOT page advances its start by 16,384 bytes. The output then has
`p_filesz = 80`, but its calculated `p_memsz` is only
`80 + align(98,392, 16) = 98,480`. The required memory extent from its new
start is `131,160 - 16,384 = 114,776`. Even rounding the emitted mapping up
to a 16 KiB page covers only 114,688 bytes, leaving the last 88 BSS bytes
unmapped. These are sizes and relative offsets of authored fixtures, not
addresses or bytes from private modules.

**Expected behavior:** preserve the input writable LOAD's entire memory
extent after the RELRO split, including its zero-fill alignment holes. For
this layout, `out_data.memsz = load_data.memsz - shift` retains that extent;
any additional format rounding must not shrink it. If deriving the extent
from sections instead, use their address ends relative to the new LOAD
start, rather than the sum of their sizes, while preserving all linked LOAD
coverage. Reject an unrepresentable layout instead of silently emitting
unmapped references. Page rounding can hide a smaller shortfall, so passing
one fixture does not make the size-summing calculation correct. The original
cycle-2 wait failure had the same cause and left `child_done` unmapped.

### Host reproduction and validation

The before-fix conversions used the SDK's `build/bin/llvm/bin/{clang,ld.lld}`.
The complete after-fix build used `build.llvm_bin()` (pinned LLVM 22.1.8), as
the image builder does; the SDK and pinned clang executables are byte-identical.
All objects, linked ELFs, conversions, SELF files and staged files were written
under private `/private/tmp/openprospero-m3t2-layout-{before,after}` directories.

| Public fixture | Before: BSS alignment / pre-BSS hole (bytes) | Before coverage | After: BSS alignment / pre-BSS hole (bytes) | After coverage |
|---|---:|---|---:|---|
| `xlate_suspend_exact_public` | 64 / 0 | Pass | 64 / 0 | Pass |
| `xlate_suspend_rep_public` | 16 / 0 | Pass | 16 / 0 | Pass |
| `xlate_suspend_wait_public` | 16 / 0 | Pass | 16 / 0 | Pass |
| `xlate_suspend_races_public` | 16,384 / 16,304 | Fail | 16 / 0 | Pass |

Reproduce the complete host-only fixture build from the repository root:

```sh
PYTHONDONTWRITEBYTECODE=1 /Users/mikolajmikolajczyk/.local/share/mise/installs/python/3.14.7/bin/python3 - <<'PY'
import sys
import tempfile
from pathlib import Path
sys.path.insert(0, 'tests/orbis')
import build
sdk = Path.home() / 'src/orbis-ports/orbsdk'
llvm = Path(build.llvm_bin())
with tempfile.TemporaryDirectory(prefix='m3t2-layout-') as tmp:
    out, dest = Path(tmp, 'objects'), Path(tmp, 'staged')
    out.mkdir()
    dest.mkdir()
    build.build_m3t2_suspend_fixtures(str(llvm / 'clang'), str(llvm / 'ld.lld'),
                                    str(sdk), str(out), str(dest))
PY
```

This builds and stages all four raw/public pairs with the real converter,
strict coverage guard and disassembly lints; all eight pass after the repair.
All four public linked ELFs also have zero gap before `.bss` after the repair.
The unchanged old race ELF/conversion fails the guard; the existing synthetic
alignment-hole rejection test also remains strict.

From `tests/orbis`, Python 3.14.7 with bytecode writes disabled:
`python3 -m unittest test_m3t2_observer test_m3t2_fixtures` passes all 29 tests.
An initial invocation selected system Python 3.9 and could not import
`tomllib`; rerunning with the explicit Python 3.14.7 path resolves that host
environment issue. `git diff --check` passes. No VM, kernel build, full image
build, commit, SDK edit, pin/patch edit or architecture/ADR edit was performed.
These host results resolve the identified fixture-conversion build blocker;
they do not establish live suspend/race behavior or authorize another VM run.

Beads task creation was attempted but failed with
`openat LOCK: operation not permitted` in the shared Dolt database (the
workspace gate lock is also denied). No bead was created, closed or synced.

## Cycle 3: third-run fixture, causal-path and tracer repairs

2026-11-07, `spike/s32-m3t2`, starting HEAD `4dd4ce48`. Evidence was read
in place from the supervisor's private `obj/check/20261107-104058/orbis/`
`xlate-checks.log`, `results.log`, and `console.log`. The supervisor reports
341 check passes; REP, races and native wait now pass. This cycle performed
source edits, host tests and Cargo tests only. No fixture/kernel/image build,
VM run, commit, push, pin/patch edit, architecture/ADR edit, retail kernel
analysis, or copying of private binaries, bytes, addresses or captures was
performed. All numbers below are counts, sizes, durations, ordinals or private
log line numbers.

### Native exact and exact-public: the ES-set baseline was never calibrated

The native raw capture spans lines3–42021; public spans225690–267708.
Decode their fixture outputs at42020 and267707: ES-clear passes;
ES-set emits **`env-fail`**, then continuation and fail. Both report
`latent-calibrated`; neither emits GPR, FP, base or YMM failure. Each has
2000 admissions/readiness/cancels,8000 copies, matching42013-record seals,
zero drops and cleanup/tracer0. Both interpreter exact legs complete their
two1000-cycle cells with `latent-retained`, zero guest status and no drops.

Cycle2 calibrated only ES-clear, then rewrote the pointers/opcode and pending
ES/IE/B fields before the ES-set loop. The ES-set comparison therefore used
an authored, newly injected legacy environment rather than an ordinary-
scheduling baseline for that mode. The explicit marker and successful FP
comparison narrow the observed failure to this continuation environment
oracle. The old capture contains no final FNSTENV bytes, so the exact differing
legacy field is not directly measured and is not claimed here.

The assembly now installs each requested ES mode **before** its ordinary
blocking calibration syscall and FNSTENV, then reloads that complete measured
baseline without reinjecting any authored field. Nonwaiting FNCLEX precedes
the final waiting FLDENV, preventing an old live pending exception from
raising #MF before the baseline is restored. The measured loop still contains
the requested pending ES-set state. The C oracle additionally requires the
requested control-mask and ES/IE bits in the baseline, even for native mode;
calibration cannot turn ES-set into ES-clear. All28 environment bytes remain
strictly compared at continuation, and translated latent retention remains
mandatory. No expected state comes from634, and the1000-cycle floors, full
FP/GPR/YMM/base checks and held-state assertions remain unchanged.

### Translated waits: candidate-copy discipline and an actual R checkpoint path

The raw interpreter capture spans224403–225684 (1276 sealed records);
public spans453107–459334 (6222 sealed records). Both have guest/cleanup/
tracer0, zero drops, and passing fixture markers for all three wait cells.
Raw has five accepted requests with successful634 counts **3,3,1,1,3**;
public has four with **3,3,1,3**. Capture precondition retries were successful
stops too, but the fixture released an unsuitable candidate after only one634.
The observer correctly rejected those requests as `missing actual repeated634`.

`capture()` now requires two successful, identical full contexts for **every**
candidate before selecting or releasing it. A failed second copy or byte
disagreement releases the stop and fails; neither is retried as a precondition.
The selected wait still has its additional copies before and after completion
while held, and the decoder's per-request repeat requirement is unchanged.

The public leg's earlier `wrong causal after` is a separate observer defect.
For its first checkpoint-source candidate, target ordinals show:

| Ordinal | Actual event |
|---:|---|
|40|Engine syscall exit; its last-hostreturn reference is zero|
|41–42|GUEST entry and normal leave|
|43–44|An ASYNC host token and successful return|
|45–47|Another ASYNC token, this request's notification, successful owned return|
|48–50|REPORT17 boundary, accepted K checkpoint, source2 readiness|
|51|Successful checkpoint return after release|

R's `drain()` can receive an ASYNC notification while outside the engine,
then reach its next checkpoint directly. Requiring a new engine exit after
that host return invented an obligation that this path cannot satisfy.
K's entry/checkpoint paths do publish readiness; no missing K readiness or
missing R REPORT17 was found. No K or R production change is needed.

The decoder now records each boundary's actual latest per-thread host return
and completed GUEST leave. The engine-interruption path still requires its
matching return before the actual engine exit. The R path instead requires
the earlier engine exit, actual subsequent GUEST entry/leave, ASYNC host token,
matching request notification, successful owned return and subsequent REPORT17
checkpoint. The boundary must reference its actual latest engine exit, and
the completed GUEST leave must belong to this registration epoch.
All relations use explicit references and thread order, never
cross-CPU timestamp sorting. A missing notification cannot be reclassified as
a direct checkpoint merely because the earlier engine had no host reference.
`notify-engine` latency is NOT EXERCISED for the R path; notify-to-checkpoint
and hostreturn-to-checkpoint are measured separately.

Strict read-only replay of both unchanged wait captures now fails at
`missing actual repeated634`. The public capture gets past its former causal
error, but neither old capture is promoted to valid evidence.

### Original interpreter tracer: memory budget, drops and ambiguous SIGKILL

`console.log` lines59–61 show4096MiB physical memory,3906MiB available and
eight CPUs. The interpreter original leg starts at `xlate-checks.log`501101;
its trailer at837544 is `M3T2-END 0 0 137`, with **no seal**. Its transport
contains336440 trace rows,434607385 bytes including framing/output, over an
event timestamp span of55.409106782seconds. Line837542 contains
**`dtrace: 19364 drops on CPU 7`**, concatenated onto a partial final state
record. Guest assertions finish, but the trace is incomplete and dropped.

The saved console has no OOM-kill report or per-process RSS measurements.
Status137 establishes SIGKILL, not its sender. Source also shows a concrete
alternative to OOM: `m2_stop` sent KILL if the tracer had not finished flushing
within just2seconds after TERM. The old16MiB/CPU double principal buffers
alone budget256MiB on eight CPUs, before other kernel/userland DTrace storage
and the translated process. This is allocation arithmetic, not a measured RSS
or proof that OOM caused this particular kill. The saved evidence cannot
distinguish memory pressure from the runner's flush watchdog.

The original interpreter leg now requests4MiB/CPU (64MiB of double principal
buffers on eight CPUs, a192MiB reduction) with1000Hz switching/draining.
Other legs retain2MiB/CPU at100Hz. The per-leg cap denominator is32 and is
restored during cleanup; `bufresize=manual` remains mandatory. The generated
D no longer hardcodes switchrate over the runner's per-leg setting. Full
state rows, original stress counts and all decoder obligations remain.
Neither allocating less memory nor requesting faster draining establishes
that the next run will be drop-free.

The tracer now gets a bounded30second TERM/flush grace, with an explicit
private marker if its watchdog sends KILL. Timer and sampler children are
stopped and reaped. The large leg samples guest/tracer RSS and free pages once
per second; its strict `M3T2-RESOURCES 1` row records sample count, sampled
maximum RSS values in KiB, minimum free pages, page size and the forced-stop
bit. Missing measurements fail the runner; malformed/duplicate rows and a
forced-stop bit fail the decoder. Sampled peaks are lower bounds, not exact
peak-memory accounting. Any drop, missing seal, partial record or nonzero
status still fails, independently of those measurements.

### Host validation and next supervisor run

With Python3.14.7 and bytecode writes disabled, from `tests/orbis`:

```sh
python3 -m unittest test_m3t2_observer test_m3t2_fixtures
python3 -m unittest test_thread_suspend test_thread_suspend_xi test_xi_decode \
  test_xi_m3_report test_m3t1_witnesses test_xlate_trace.XlateTrace \
  test_xlate_trace.XlateLints test_xlate_trace.M3Integrity
```

The focused suite passes34 tests (4.072seconds on the final source);
the broader suite passes137 (173.026seconds). Coverage includes actual C
oracle mutations of all28 continuation environment bytes and mandatory ES
mode, calibration ordering, raw/public C and assembly syntax, repeated copies
on every retry, failed/changed second copies, actual R versus engine causal
chains, missing notify/leave/wrong token or host reason, stale engine references,
an intervening engine return, shuffled CPU rows,
component latency, strict resource framing, sampled-peak arithmetic, graceful
flush versus forced kill, knob restoration and cleanup. Generated D equals
its generator; shell syntax and `git diff --check` pass. The broader sweep
reports the pre-existing unclosed-file ResourceWarning at `build.py:577`.

From `runtime/orbis-xlate`:

```sh
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/openprospero-m3t2-cycle3-cargo \
  cargo test --offline --workspace --quiet
```

All145 Cargo tests pass (9 c1gate,23 c1run,110 runtime,2 ABI,1 layout probe).
The compiler reports existing suspicious-runtime-symbol-signature warnings
in x86jit's libcalls declarations. No production runtime source was changed.

For the next authorized supervisor run, stage fixtures, runner, generated D
and decoder together and retain the source/hash manifest. Expected behavior:
native exact/raw-public pass both1000-cycle modes without `env-fail`;
translated wait/raw-public preserve all three strict cell assertions and every
candidate has repeated frozen634 copies; the R-drain checkpoint validates
without a fabricated engine exit. Original interpreter must finish with
guest/cleanup/tracer0, a matching seal, zero drops and forced-stop0. Inspect
the sampled resource row and console if it still fails; forced-stop1 identifies
the runner's KILL, whereas low-memory samples alone do not establish OOM.
Loss-free FreeBSD D compilation/execution and exact native scheduling remain
unverified until that run. Compiled/deferral cells remain NOT EXERCISED and
full original-suite acceptance remains BLOCKED by M3t-3.

`bd prime`, task access and a cycle3 bug-creation attempt failed to open the
shared Dolt store with `openat LOCK: operation not permitted`; `bd doctor`
reports embedded mode unsupported. Tracking could not be updated in this
sandbox. No bead was closed or synced.

## Cycle 4: fourth-run return binding and bounded original-suite evidence

2026-11-07, `spike/s32-m3t2`, starting HEAD `4559b918`. Read the fourth
supervisor run in place under private `obj/check/20261107-115143/orbis/`.
The supervisor reports native exact/raw-public and raw wait passing. This
cycle changes source and documentation and runs host/Cargo tests only: no
production/staging build, VM, commit, push, architecture/ADR edit, pin/patch
edit, retail kernel analysis, or copying of private binaries, bytes, addresses
or captures. Numbers below are counts, durations, source sizes, ordinals or
private-log line numbers. Request/epoch/token names are aliases, never private
identity values.

### Public interpreter wait: an old ASYNC return had no admission edge

The failing capture spans private `xlate-checks.log`453527–459798. It has
6266 sealed records, guest/cleanup/tracer0, no DTrace diagnostics and passing
fixture assertions. Validation reaches `unbound notification/return` at its
first checkpoint-source readiness. Call this request A, registration E and the
unrelated ASYNC token T. The relevant target program order is:

| Private line | Target ordinal | Evidence |
|---:|---:|---|
|459328|40|Engine syscall exit|
|459329–459330|41–42|Actual GUEST entry and normal leave, registration E|
|459332|43|Host ASYNC token T|
|459334|44|Successful owned host return for T|
|459340|47|Guest signal handler witness|
|459345|52|Another normal engine exit, referring to return44|
|459346|53|REPORT17 boundary referring to engine52|
|459351–459352|54–55|Accepted checkpoint and readiness for A/E|
|459385|56|Successful checkpoint return after release|

Admission A is the requester's ordinal5625 (private line459350). No
notification row covers A; the capture's only notification, at459420, belongs
to a later request. Return44's measured timestamp precedes admission A by
843001ns, but neither event reaches the other in the old causal DAG. The
parser's guard-free-checkpoint path demanded `before(return44, admissionA)`;
its producer had never recorded that cross-thread edge. CPU-buffer line order
is also different from that timestamp order and cannot establish causality.

This is an observer binding gap, not evidence of a kernel N/R ordering defect.
The older ASYNC served a guest signal; K can admit a request while R is already
outside the engine and subsequently accept its ordinary checkpoint without a
new request notification. N only publishes a notification for the actual
selected pending suspension generation. No functional K/N/R change is needed.

The v2 producer now stores each target's latest completed host-return event ID
and reads it synchronously in the `admit.prior` field. The DAG therefore gains
the real observation edge from that earlier return to admission. The inherited
`m3-host` SDT probe retains token/reason positions and adds the actual XI
registration generation in argument2; the `host.epoch` row no longer has to
infer registration from a previous GUEST entry. Validation requires the prior
return's target, token ownership, successful result and actual registration
E to match. A later unrelated return, absent notification, wrong epoch, wrong
owner or wrong token remains a failure. Old timestamps never become proof,
and the old capture is not retroactively accepted as v2 evidence.

### Original native/interpreter: trace the companion, aggregate full stress

Both original legs finish guest/cleanup/tracer0 and have seals, but report
principal-buffer drops: native100; interpreter93726 across multiple bursts. They remain
invalid captures. This cycle changes the observation design rather than
claiming that another buffer/drain adjustment makes full-state stress lossless.

`thread_suspend core` now first runs a separate bounded authored companion
through the existing assertion bodies: exactly4 completed iterations of spin,
nanosleep, CV-GC, racing-GC, each of8 wait families and EVF races. Setup, read,
signal, owner and all8 sleeping-owner checks run too. The companion nanosleep
floor is2 of4; the full pass still requires50 of100. Its requests retain every
causal, frozen-copy, actual operation, ownership, epoch/token and cleanup
obligation. Workers are reaped before the observation switch; no open request
or checkpoint is truncated between passes. Wait precondition retries remain
actual sampled requests and are validated. A failed companion ends red before
starting stress.

The subsequent full core pass retains all original assertions and loops:
300 spin,100 nanosleep,300 CV-GC,500 racing-GC,30 per wait family and1000 EVF
races. Real completed-loop counters advance only after an entire successful
iteration. Dedicated per-case summaries expose those counts; the decoder
requires the exact full counts and every original/companion assertion group.
The default full/lifecycle selection retains its original execution scope and
M3t-3 dependency.

The runner supplies `M2_ORIGINAL` for both tiers. During the full stress pass,
every principal-row producer and its request-keyed dynamic state updates are
disabled. Actual SDT/syscall probes instead update fixed-cardinality DTrace
aggregations keyed by case, metric and outcome. Real single-write case/mode
dispatches select allocation only; stdout claims cannot create a request,
checkpoint,634 copy or syscall result. Metrics include requests, readiness
sources, accepted checkpoints, checkpoint/host returns, actual copies,
cancellations, syscall632/633/634 entry/returns and nonzero errors, plus
actual syscall240 ready snapshots for the nanosleep entry floor. Any replacement
exec, runtime stop, unexpected outcome or unknown key fails.

Per-case consistency requires request=ready=successful632=cancel,
actual634 copy/return agreement, syscall entry/return agreement, matching error
counters and checkpoint coverage. Actual REPORT17 invocation counts must match
checkpoint-return counts, including idle attempts and EINTR retries. Several
accepted generations may share one wait-loop invocation during immediate
re-suspension; no separate return is demanded for each readiness. A bounded
per-thread case slot binds each checkpoint return to its invocation, even if
an idle transaction straddles a main-thread case-label change. Accepted
generations retain their request case; successful-return coverage is required
over the full stress pass because an invocation may start in an earlier case. Non-wait stress request/copy totals must
match completed loops exactly. Wait families permit additional accepted
precondition candidates, but duplicate632 and second633 EINVAL counts must
still match their30 completed loops. Setup/read/signal/owner/sleeping-owner
also need real kernel evidence, and every sampled stress case needs its own
detailed requests. The minimum without precondition retries is65 companion
requests and2453 full-stress requests; larger wait totals must satisfy all
consistency checks, not a global sample floor alone.

Private wire grammar is now `M3T2-CAPTURE 2`, `m3t2 2`, `m3t2-v2`.
`M3T2-AGG 1 CASE METRIC OUTCOME COUNT` rows carry totals;
`M3T2-MODE 1 MODE COUNT` requires each mode once. An independent
`M3T2-TOTAL 1 COUNT` aggregation seals the sum of every metric count, detecting
loss of even an entire otherwise optional metric row. `M3T2-COUNT` separately
seals detailed principal rows. Unknown versions/keys, duplicate keys, malformed
rows, partial snapshots, nonzero statuses and all DTrace diagnostics stay fatal,
including principal drops, aggregation drops (`aggdrops`) and dynamic-variable
drops. Resource measurements and the flush watchdog remain in force. Aggregate
stress counts prove coverage/consistency; individual stress-wide causality is
not claimed. Detailed latency distributions now describe the companion only.

### Host validation and expected next supervisor run

From `tests/orbis`, with Python3.14.7 and bytecode writes disabled:

```sh
python3 -m unittest test_m3t2_observer test_m3t2_fixtures \
  test_xi_signal.XiSignal.test_production_transport
python3 -m unittest test_thread_suspend test_thread_suspend_xi test_xi_decode \
  test_xi_m3_report test_m3t1_witnesses test_xlate_trace.XlateTrace \
  test_xlate_trace.XlateLints test_xlate_trace.M3Integrity
```

The focused/transport suite passes38 tests (4.893seconds); the broader suite
passes137 (173.885seconds). Tests exercise the actual host transport and
registration witness, sample/full dispatch and failure propagation, exact
sample/full loop allocation, shuffled CPU rows, prior return binding and
wrong target/epoch/token/later-return mutations. Synthetic native and
interpreter captures exercise all65 detailed requests and full per-case totals,
missing case samples/assertions/counts, short stress, missing/corrupted
request/copy/return/error/checkpoint data, multiple generations sharing one
checkpoint invocation, idle invocations spanning a case-label change, unknown/duplicate aggregates,
independent seals, old-version rejection and all drop classes. The host suites compile disposable adapters and test fixtures in temporary
directories; no production artifacts were built or staged. Static checks
require every per-event producer to be sample-gated and stress aggregation
bodies to avoid principal output and request-keyed state. Generated D equals
its generator; shell syntax and `git diff --check` pass. The broader run emits
the existing unclosed-file ResourceWarning at `build.py:577`.

From `runtime/orbis-xlate`:

```sh
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/openprospero-m3t2-cycle4-cargo \
  cargo test --offline --workspace --quiet
```

All145 tests pass (9 c1gate,23 c1run,110 runtime,2 ABI,1 layout probe).
Existing x86jit libcalls runtime-symbol-signature warnings remain. No runtime
behavior was changed.

For the next authorized supervisor run, stage the updated module/probe,
fixture, runner, generated D and v2 decoder together, with the source/hash
manifest. Expect public interpreter wait's old unrelated return to bind at
admission without an invented notification, while retaining both real
notification paths and all wait/417/repeated634 assertions. Expect original
native and interpreter captures to contain a bounded companion's causal rows
and compact full-stress totals, exact2440 completed stress loops, every case
assertion, matching principal/aggregation seals, zero drops and all statuses0.
Interpreter resource measurements must be present and forced-stop0. Loss-free
FreeBSD D compilation/execution and live behavior remain unverified until that
run. Compiled/deferral cells stay NOT EXERCISED; full-suite acceptance remains
BLOCKED by M3t-3. No further build or VM was performed here.

Beads access and cycle4 task creation failed with `openat LOCK: operation not
permitted` (the shared workspace gate was also denied). The configured local
and global Beads skill paths were absent. No bead was created, updated, closed
or synced; attach this handoff to the existing packet issue from a writable
supervisor session.

## Cycle 5: fifth-run diagnosis and observer lifetime repairs

2026-11-07, `spike/s32-m3t2`, starting HEAD `f0144b7e` (cycle4).
Evidence was read in place from private
`obj/check/20261107-131200/orbis/xlate-checks.log` and `orbis.log`, and from
sections5 and7 of the private `s32/m3t2-Q/ledger.md`. No private bytes,
addresses, FP payloads or binaries were copied into the repository. No retail
kernel was read or analyzed. No production build, VM, commit, push, pin/patch
change or architecture/ADR edit was performed. Host test adapters and Cargo
test artifacts were disposable temporary outputs.

The four remaining diagnostics have three causes in H. The saved evidence and
production-code host regressions do not establish a runtime/kernel defect.
Each repair preserves the ledger's requirement at the actual boundary; no
missing execution tier or lifecycle dependency is promoted.

### Interpreter wait and wait-public: return sampled at publication too early

Raw wait: header224387, REPORT17 boundary225215, admission225218,
ASYNC host225219, notification225220, successful owned return225221,
checkpoint entry225222, readiness225223, trailer225729. Public wait:
header453170, admission458961, REPORT17 boundary458962,
ASYNC host458963, notification458964, successful owned return458965,
checkpoint entry458966, readiness458967, trailer459496. These are private
log line numbers only. Both calls have already completed their actual GUEST
entry/leave transaction before this sequence. Per-target ordinals establish
publication -> notification/return -> checkpoint, independently of CPU-buffer
line order or cross-CPU timestamps.

Ledger5 requires normal engine/helper return, cleanup and CTL5 to finish
before an accepted checkpoint, with no active token. Ledger7 permits a
completed GUEST call to proceed through cleanup/import to the gate, without a
new engine exit or mandatory new notification. When a real ASYNC interrupts
the host between publication and CHECKPOINT, its matching CTL5 must return
before K accepts the checkpoint. That is exactly what these captures show.
`run.rs::checkpoint` publishes, reports17, then calls the forwarder; report17
is not the kernel's checkpoint-entry probe.

H saved `last_returns` at REPORT17 and required the notified return to precede
that publication. Thus it ignored the successful return observed immediately
after publication, producing "missing normal owned return before checkpoint".
The decoder now records the latest owned return at the actual checkpoint
probe and requires notification -> matching successful return -> checkpoint.
It rejects an active token both at publication and at kernel acceptance.
The engine-interruption and completed-GUEST drain paths, target/registration,
token ownership, ordinary engine return and guard-release checks remain.
No R/K change is needed for this failure.

Host mutations cover notification/return between publication and checkpoint,
shuffled CPU rows, active token at publication/acceptance, a late return,
wrong token, failed return and removed notification. The existing direct
checkpoint, prior-return, actual engine and completed-GUEST mutations remain.
Read-only replay of both unchanged saved interpreter wait captures now reports
**core evidence valid (5 detailed requests)** each, retaining all selected
wait, repeated634, handler and successful/rejected417 assertions.

### Original native signal: the authored case has no634 operation

Native original: header459502, trailer460951. The signal case's real
aggregations contain exactly one632 call/success/request/readiness, one633
call/success and one ECANCELED cancellation. There is no634 call, result or
copy. Interpreter stress independently has the same zero634 behavior.
`thread_suspend.c::spin_read_signal_tests`, after `original_case("signal")`,
sets the handler, spawns and suspends the target, sends the signal with433,
checks that the handler waits while held, then resumes and checks handler
exit. It never invokes `get` or634. This is native fixture semantics, not a
misallocated probe or missing aggregation key. The authored signal assertion
passes in the saved run.

H incorrectly applied `successful634 >= requests` to every case, including
this signal-only assertion. Only the named signal case now requires zero634
operations/copies. Its real request/readiness/success/cancel floors and the
original assertion remain required. Other cases retain their actual copy
floors, exact completed stress counts, copy/result equality, duplicate errors,
and per-case companion evidence. No fixture or aggregation producer was changed.

Synthetic native/interpreter suites now model zero634 in this case, reject an
unexpected signal634 and still reject removal of all real read copies even
with consistent operation totals and a recomputed seal. Read-only replay of
the unchanged saved native original capture now reports **core evidence valid
(65 detailed requests,2453 aggregated stress requests)**.

### Original interpreter entry snapshot: request lifetime erased a causal edge

Interpreter original: header460957, trailer492236. The first failed snapshot
references nanosleep entry462050; admission462094, readiness462095,
actual634 copy462105 and successful result462106 precede normal633
cancel462115. The target's real leave is462125. The snapshot has the same
target, registration epoch and all1280 bytes as its referenced original entry.
Across all56 source1 snapshots, every referenced entry's target, epoch and
bytes match. Thirty subsequent leaves have `ready=0`;22 of those leaves are
visited before their cross-thread readiness by the DAG traversal. None is
causally before its readiness. The failure uses traversal order as if it were
the missing cross-thread lifetime edge.

K keeps `st->entry`, `entry_epoch` and `in_syscall` independently of the
request. Admission freezes a separate `st->context`;633 removes the request
and clears readiness, while the real wait can continue. In H, cancellation
also cleared `m2_active`. The later leave looked up readiness through that
now-empty request slot and emitted0. Its program-order edge therefore did
not connect to the earlier readiness on the suspender's CPU. A legal
topological traversal could visit leave and even a successor entry first;
H's active-entry lookup then falsely rejected the correct frozen image.

The producer now keeps a per-target `m2_entry_ready` slot for the current
immutable entry, sets it on source1 readiness, and retains it through633.
`leave.ready` reads that slot and supplies the missing readiness -> leave
edge; entry and leave clear it at their own lifetime boundaries. The decoder
additionally verifies a nonzero leave readiness belongs to that exact
entry/target/epoch/source. The record grammar remains v2. The original strict
active-entry and full-byte equality checks are retained; timestamps do not
replace a missing edge. The saved interpreter capture still fails, because
its lost causal references cannot be recovered as measured evidence.

A host regression models resume-before-completion followed by leave/re-entry;
it accepts the retained edge with shuffled CPU rows and reproduces the old
failure when that edge is removed. Wrong snapshot bytes/target/epoch remain
failures. Two added ASan/UBSan production-K adapter scenarios verify that a
successor request during the same active call captures the immutable original
entry despite staged completion, and that a completed/re-entered call instead
captures fresh bytes for its new request generation. Both verify actual634
stability across staging/leave and copyout EFAULT. The existing registration,
OSD/TID reuse, cancellation, entry/leave races and stale-generation tests remain.
The production renderer and kernel/runtime lifetime code are unchanged.

### Host validation and next supervisor run

Use Python3.14.7 explicitly: the shell selected system3.9 in `tests/orbis`
on the first attempt, which failed imports on missing `tomllib` before tests
ran. With bytecode writes disabled, the focused observer and XI ownership
suite passes32 unittest methods, including29 production-K ASan/UBSan scenarios
and FreeBSD-header syntax checks. After the final observer edits, all30
observer methods pass again. The synthetic suite checks generated D equality,
declarations/provider allowlist, v2 seals, all original case floors and both
new causal paths.

The broader host suite passes144 methods in171.543seconds, using the same
Python and bytecode settings, from `tests/orbis`:

```sh
python3 -m unittest test_m3t2_fixtures test_thread_suspend test_xi_decode \
  test_xi_m3_report test_m3t1_witnesses test_xlate_trace.XlateTrace \
  test_xlate_trace.XlateLints test_xlate_trace.M3Integrity
```

Together with the focused32, all176 host unittest methods pass. The broader
suite emits the existing unclosed-file ResourceWarning at `build.py:577`.

From `runtime/orbis-xlate`:

```sh
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/openprospero-m3t2-cycle5-cargo \
  cargo test --offline --workspace --quiet
```

All145 Cargo tests pass (9 c1gate,23 c1run,110 runtime,2 ABI,1 layout probe).
Existing x86jit libcalls runtime-symbol-signature warnings remain. No runtime
behavior was changed. Shell syntax and `git diff --check` pass.

Replay across all14 unchanged saved legs now finds valid core evidence for13;
the original interpreter retains the missing-entry-edge failure described
above. Overall verdicts remain false for the unexercised compiled/deferral
cells and the M3t-3 dependency, including legs with valid core evidence.

For the next authorized supervisor run, stage `observer.d` regenerated from
`observer.py` together with `m3t2_observer.py` and record the source/hash
manifest. Expect both interpreter wait legs to bind their successful CTL5 at
kernel checkpoint entry, the native original signal case to require no634,
and interpreter original entry readiness to remain causally before leave even
when633 happens first. Retain the65-request bounded companion, full original
stress counts/floors, resources, all guest assertions, zero drops, both seals,
and guest/cleanup/tracer0. The changed D producer still needs live FreeBSD
compilation/execution validation; host tests do not establish a fresh VM pass.
No new kernel/runtime behavior or fixture change needs staging for these fixes.
Compiled cells remain NOT EXERCISED (`xj-ir6.18`), actual compile deferral remains
NOT EXERCISED (`xj-ir6.19`), and full-suite acceptance remains BLOCKED by M3t-3.

Beads prime and cycle5 issue creation failed to open the shared database with
`openat LOCK: operation not permitted`; the shared workspace gate was also
denied. The configured local/global Beads skill files are absent. No bead was
created, updated, closed or synced; attach this handoff to the existing packet
issue from a writable supervisor session.


## Packet U7 handoff (2026-11-08; no live rerun)

Scope: `spike/s32-m3t2-u6`, base8e08d0c4. Pin7f6ba66 →
5a04b74d3c7e798b5c3d4bc00a28093eaf6fe5df. The clean pinned checkout was
read only; `runtime/orbis-xlate/build.sh --link-only --x86jit` linked it inside
this worktree. No commit, remote sync, runtime/kernel/image build or VM run.
Host tests compile their portable C probes and own fixtures.

### Audit and adaptations

The range has three commits across nine upstream files:

- ddecda5 adds consuming `Vm::shutdown`, `Backend::shutdown`, reports/errors,
  vCPU lifetime accounting, backend/cache/memory destruction order, cancellation,
  joined workers, inert weak diagnostic queue handles, and a configurable worker
  spawner. Vm Drop also joins before releasing cache/memory. Runtime process
  lifecycle is deliberately still M3t-3. The local forced-region adapter forwards
  shutdown. The diagnostic adapter uses a shared optional slot: shutdown takes,
  joins and destroys the concrete backend even while metrics remain retained;
  primary profiles retain their direct backend and existing timing path.
- c75c162 changes the upstream AMD native x87 pointer test: at most32 captures,
  selecting one with nonzero pointers at both observations after task switching
  might have lost ES-clear pointers. It changes no engine behavior or local ABI.
- 5a04b74 adds Interrupted path/rip/chain_link, with owned lifetime until the next
  run. The dispatcher reports Unknown before choosing a unit; interpreted and
  compiled boundaries identify the execution that checked the request. A resolved
  direct link, including a self-link, sets chain_link. REP iteration exits retain
  Helper/String and caller; x87 helpers return atomically before the subsequent
  compiled boundary is observed. Retained ExitRequest request_exit remains a
  single atomic fetch_or with no allocation/locks/TLS; the literal signal-safety
  confirmation is updated to the new full pin.

REPORT22–24 copy the owned interruption path before REPORT21/20/13. REPORT25
records published host ranges and their compiled guest entries independently.
Function prologues may have no source location; an actual interruption path plus
its containing published range binds execution to the authored unit. Publication
alone supplies no execution evidence. Region metadata must equal the actual
forced compilation entry, including helper callers. M3t-1 async evidence binds
admission/token/normal return/delivered RIP; M3t-2 additionally binds request,
epoch, target, engine export, checkpoint and frozen snapshot. Old `executed`
PC-only rows cannot discharge the new suspend execution requirement.

All four U5 findings are addressed: forced entry equality, unconditional
LifterFetch for fetch-straddle, helper rejection for ordinary interpreter fault
cells, and precise split stores in the shared amd64/arm64 smoke VM factory.

### Six Mac VM failure diagnoses

The private20261107-210329 fault rows for raw/public shadow dfl/ign/masked
have CompiledBlock/Region identity, metadata instruction RIP, and zero transfer
site/width. The null read is refused as GuestMap by the nonzero guest-base engine
view, before a host access. A new real-engine test reproduces this with both
compiled backends. These three authored policy cells require that checked form,
metadata RIP equal to the independently captured fatal trap RIP, correct native
fatal signal/address, and the actual forced entry for regions. Their tier proof
comes from the owned fault path; no preceding nonfaulting witness or host recovery
is invented. Other exact memory cells retain their transfer-site requirements.
Old captures cannot prove the new pin or missing publication witnesses and are
not rewritten or relabeled as fresh passes.

### Cells now required

- M3t-1 raw/public async/spin: interpreter/block/region owned execution within
  m3_spin_a…f, plus real compile deferral. Faulting regions and helper callers
  require equality with the independently recorded forced entry.
- M3t-2 raw/public exact ES-clear/ES-set: actual block and region boundaries;
  chain profile also requires a resolved direct link, including self-links.
- M3t-2 raw/public REP: Helper/String, authored block/region caller, authored
  sf_copy/sf_rep_copy unit, architectural sf_rep_copy RIP, and partial RCX using
  acknowledged CpuState (0 < RCX < original RDX), compared with K freeze/634.
  The helper profile is scheduled for this authored REP fixture.
- Automatic captures schedule native/interpreter/block/region for all images,
  chain for exact, helper for REP, and the existing separate compile-deferral
  profile for the cold compile fixture. This is23 raw/original command legs
  without firmware,42 when staged public legs are available. Missing witnesses
  are red. Returned x87 uses its following compiled boundary, never Helper/X87.

### Remaining NOT EXERCISED / acceptance dependencies

- M3t-1 fetch-straddle block/region, including the block fallback in the helper
  profile: the required LifterFetch refusal happens before compiled execution.
- Blocked M3t-2 GUEST-entry masked-read/sigsuspend-mask have no Interrupted
  execution boundary; the new engine accessor does not prove their compiled
  entry. Original-suite compiled cases lack authored unit symbols. These are
  explicit capture gaps, never inferred from profile selection or publication.
- A cold request taken at Unknown dispatcher/compile boundaries proves owned
  deferral but cannot prove execution. A real compile-overlap miss stays
  NOT EXERCISED; latency components with no causal samples stay unmeasured.
- Internal-target and all18 independent driver scenarios remain: before-run,
  checkpoint-to-run, exit-consumption, fault-token-then-suspend,
  suspend-token-then-fault, signal-token-then-suspend, suspend-token-then-signal,
  entry-admission-race, final-return-race, early633-ECANCELED, requester-EINTR,
  owner-exit, target-exit, replacement-generation, registration-revoke-and-TID-reuse,
  SIGKILL, SIGSTOP-SIGKILL, host-helper-normal-PC-return.
- Missing staged public artifacts remain NOT EXERCISED. The full original suite
  still requires M3t-3 guest fork/exec/debugger lifecycle. All fresh FreeBSD SDT
  compilation, VM captures, zero-drop/count seals, exact native calibration,
  original stress floors and request/snapshot/continuation checks remain required.

Beads remains unavailable: shared Dolt `openat LOCK: operation not permitted`
(and workspace gate denied). Local/global Beads skill files were absent. No
issue was created, updated, closed or synced. No protected architecture/ADR,
source pin infrastructure, patches or upstream source was changed.


### U7 validation and diff

Final affected host modules:305 tests pass (`test_xlate_trace`,
`test_m3t1_witnesses`, `test_m3t2_observer`, `test_execution_paths`,
`test_fault_paths`, `test_xi_m3_report`, `test_xi_decode`, both fixture contracts,
`test_thread_suspend_xi`). The final strict parser subset is86/86; the separate
runner regression is1/1 with21 mutation subcases. Tests prove that the compiled
fetch gaps keep the runner red, rather than weakening the oracle to make its
synthetic matrix green. Existing unclosed-file ResourceWarnings remain.

From runtime/orbis-xlate, `RUSTC_WRAPPER= CARGO_BUILD_JOBS=4 cargo test --offline
--locked --workspace`:152 pass (9 c1gate,23 c1run,117 runtime,2 ABI,1 C layout).
New real-engine regressions cover checked GuestMap null loads, resolved self-links,
returned x87 boundaries and evidence clearing, retained diagnostic metrics across
VM shutdown, and precise split stores in the shared smoke factory. Existing
upstream libcalls signature warnings remain. The pinned checkout's
`cargo test --offline --locked -p x86jit-tests --test exit_request` passes41/41;
its target directory was placed inside this worktree and its source stayed clean.
That suite includes interpreter/JIT/region REP interruptions and returned x87.

An early broad discovery during edits ran1745 tests, with stale synthetic-matrix
failures subsequently fixed and rerun as above. Its unrelated gate failures were
reproduced separately: `PYTHONPATH=tests/orbis python3 -m unittest test_gate`
runs15 tests,3 pass/12 fail at the keys stage. Gate.execute's temporary repository
omits tools/test_no_sony_keys.py, now required by the unchanged tools/check.sh.
No gate behavior or key scanning was relaxed to hide this infrastructure failure.
Shell syntax, formatting of changed Rust files and git diff --check pass. Full
workspace cargo fmt --check also identifies the pre-existing c1run module-order
formatting difference; that unrelated file was left untouched.

The uncommitted diff comprises the runtime pin/build confirmation and shutdown
adapters, scalar XI witness admission/layout probes, both generated observers,
strict fault/execution validators, capture symbol transport and tier scheduling,
regression fixtures/tests, and these protocol/coverage notes. No guest fixture
assertions, stress floors, native calibration requirements, FP comparisons,
operational XI layouts or lifecycle acceptance conditions were relaxed. Fresh
FreeBSD validation must stage the matching kernel module, translator, generated
observers and Python validators together because REPORT22–25 are new.
