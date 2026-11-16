# S32 M2t-2 packet H: sparse measurement tooling

Source and synthetic-test packet, not C1 measurement data. No commit, release
build, kernel/engine build, VM or measurement run was performed by H. The C1
selection is opt-in and does not change the ordinary full gate or M2t-1's
“not C1” diagnostics and differential signatures.

`c1.py` consumes F's built fixture manifest and R/G's frozen schemas. `c1.d`
records only process exec/exit, XI registration/reports, three raw-register
getppid markers and failures. It does not read guest payload pointers, capture
a syscall transcript or estimate kernel nanoseconds with profile samples.
It captures raw rdi/rsi/rdx/rcx/r8/r9 from the amd64 syscall entry frame; FreeBSD
fast_syscall puts raw r10 in tf_rcx. Both native Orbis and XI fetch preserve this
representation. The supervisor must verify CTF/probe names and all six values
on fresh native/translated fixtures before retaining data. No `-Z` hides absent
probes. execname is the kernel's 19-character MAXCOMLEN basename; captures are
serial and the parser requires one PID, one exec/exit and main-thread markers.

The wire trace is `C1|1|EVENT|pid|tid|timestamp_ns|...`; BEGIN/END have only the
timestamp. MARK has F's six raw fields. REGISTER has XI version. REPORT has
kind/a/b/c. Unknown records, duplicates, missing/reordered marker sequences,
negative raw intervals, DTrace stderr/drops/errors, unexpected signals/refusals,
failed status, missing cleanup, config/pin/hash mismatches and bad checksum/work
invalidate the attempt. Buffered cross-CPU lines are sorted by monotonic stamp;
semantic order must still be ready/start/end. The separate checksum record is
exactly F's 80 bytes; init twins have no checksum record and retain their own
exit status (7 for empty, 0 for thread). Timings are entry-to-entry and retain
the START return path. Empty correction and FP deltas stay signed.

XI.md freezes the test-only bits and report assignments. Primary means FP on,
counts/observer off and no phase reports. Separate diagnostic rows expose shared
compile/observer snapshots and per-thread instruction/call counters. Shared
compile values are never summed across threads or alternate phase/drain scopes.
Lock hold/wait stay UNMEASURED at this pin; the prospective X histogram schema
is validated with invented numbers only and has no enabled producer.

## Frozen invocation plan

Use a private JSON file with schema `openprospero.c1-plan.v1`. It contains:

- `oracle_profile: EPYC-Rome-v1`, `environment: mac-tcg-amd64`,
  `ordering: full-tso`, full 40-digit `x86jit_pin`.
- `fixture_manifest_path`, relative to the plan or absolute, pointing to F's
  actual `c1-fixtures.json`, and its exact-byte `fixture_manifest_sha256`.
  load_plan verifies it, validates the whole protocol and reference arithmetic,
  and embeds the parsed copy for deterministic Run/Plan command traversal.
- `invocation_manifest_sha256`, naming the separate frozen complete invocation
  manifest: source/QEMU/kernel/toolchain/sysroot hashes, actual CPU/memory,
  CPUID profile/capture, XI version, flags, clocks, ordering/EnTSO attestations,
  firmware manifest ID, thermal/load/suspend status, fixed order seed, pilot
  work/timeouts and overhead controls. An opaque hash is a provenance link,
  not automatic validation of those external attestations.
- Actual guest `translator_sha256` and `kernel_sha256`. Every attempt checks
  these plus its image and staged fixture manifest hashes before changing knobs.
- `calibration`, a nonempty reference to the fresh current-pin, EPYC-Rome-v1
  full differential calibration artifact, not a claim supplied by this worker.
- `owner_limits`, sourced terms with `unit` and `source`. Omit an unknown value
  or use null, then retain UNKNOWN in M's worksheet. Memory/cache allowances are
  inputs, not inferred from backing size, this code, or old 20 GiB smoke data.
- `attempts`, each with exactly `id`, `session`, `repetition`, `pair`, `order`,
  `image`, `leg`, `config`, `timeout_s`. IDs are unique; session/pair IDs use
  letters/digits/underscores/hyphens. Order is AB or BA, repetition >=1, leg
  native or translated, timeout 1..300 seconds selected by the pilot. Images
  must resolve uniquely in the built fixture manifest. Config has exactly
  `mode` (E0/E1/T/R), boolean `count`, `observer`, `fp`, and `timing`
  (primary/diagnostic). No implicit environment knobs are accepted.

For example, one attempt object (configuration only, no measurement) is:

```json
{"id":"tcg1-int-1","session":"tcg1","repetition":1,"pair":"int-1",
 "order":"AB","image":"xlate_c1_static_integer_warm","leg":"translated",
 "timeout_s":60,
 "config":{"mode":"E0","count":false,"observer":false,"fp":true,"timing":"primary"}}
```

Populate an equal-N/warmup empty control in the same session/pair/repetition/
leg/configuration, and use distinct IDs for all attempts. Native1/native2/
translated init legs also have distinct attempt IDs. Run two untimed warmup/
calibration attempts before the retained ten, and keep their separate labels
out of retained summary inputs. A cold cell always starts a fresh process.
A plan can describe one pilot cell or an entire serial amd64 session; it never
starts a second VM. macOS/HVF c1run and c1gate are separate native invocations
using their existing packet README recipes.

`python3 tests/orbis/c1.py --plan PRIVATE_PLAN` validates without launching
anything. `--attempt ID --program` prints its guest command. `--attempt ID
--parse RAW_FRAME` validates a saved sparse frame and prints JSON. In Python,
`parse_key_values(stdout, expected, kind='c1run'|'c1gate', status=0, stderr='')`
validates the existing R/G key spellings, phases, work, counters and raw signed
arithmetic. Supply a frozen expected dict containing all required provenance,
configuration and work/hash fields. It rejects malformed/duplicate output,
failed/truncated invocations and unlabelled proxies. R's runner-syscall-exit
boundary is distinct from the kernel-entry boundary; do not pool them.

`corrected_pair(work, empty)` checks all matching dimensions and retains raw,
empty and signed corrected ns. `summarize(rows)` accepts one cell only, retains
slow valid observations, reports per-session median/MAD/min/max, pooled p50/p95,
a deterministic 95% session-cluster bootstrap, >10% drift alarm, and repetition/
balanced-order completeness. Three sessions imply limited interval stability;
no summary is labelled C1 MEASUREMENT COMPLETE. Never bootstrap individual
observations as independent sessions or average unrelated workload ratios.
The supervisor joins matched cross-leg work/count rows and transfers sourced
intervals to M's worksheet. Missing or nonpositive corrected denominators leave
ratios inconclusive, while raw signed observations stay in the artifact.

G's boundary is publication-native-proxy, untagged FreeBSD syscall, with native
handler included. Actual schema names include environment_asserted, target_os,
target_arch, ordering_requested, timing and x86jit_commit. H preserves UNKNOWN
real_xi_ns/additional_xi_cost_ns and UNMEASURED hvf_exit_cost_ns. Compare the same
five G cells on both ISAs. No untagged call becomes arm64 XI; one svc does not
establish one QEMU/HVF exit. Reconcile handler cost with K before projecting.

## Execution and ordered supervisor handoff

1. Integrate/review H's XI mirrors, test bits, phase scope and shared-thread
   counters with R/F/G/M. Check the main EPYC-Rome-v1 change actually landed.
   The adopted X pin supplies diagnostic-only compile-lock snapshots (XI.md).
   Changing the pin invalidates affected calibration/measurements. Keep absent
   lock rows UNMEASURED; completed snapshot entries are separate nested groups,
   never a drained or additive total. Freeze the complete manifest, pilot plan and fixed ordering seed.
2. Run portable tests below, then build matching kernel/amd64 translator and
   the C/Rust layout/constants probe, F's static/dynamic/init images, macOS and
   FreeBSD arm64/amd64 c1run, and native FreeBSD c1gate, serially using the
   existing packet recipes. Verify ELF/dependencies and hashes. F's opt-in
   builder now includes c1.py/c1.d/c1-harness.md in its contract-source hashes; it still
   bypasses all default C1 builds. Stage its artifacts alongside a validated
   ordinary payload tree, matching translator, title firmware tree and kernel.
3. Run the current full amd64 gate and original `OP_TITLE_REQUIRED=1 ...
   --only xlate` differential checks outside the worker, with real exit 0 where
   the gate requires it and no hidden SKIP. Verify raw marker registers and
   CTF/probe availability. These are calibration runs, not timing repetitions.
4. Validate current-pin HVF smoke/dispositions, clocks/CNTFRQ and EnTSO on every
   CPU. Run c1run correctness E0 first. The HVF host CPU stays Apple host, and
   the runner emulates the declared oracle profile. Arm64 gate scope remains G's
   accepted proxy with unknown extra XI cost.
5. Pilot sparse oracle CPU/init, c1run and G cells to select equal work and
   timeouts. Target hot work >=250 ms and >100 timer ticks. Primary init timeout
   is max(60 s, 5× pilot p95), initially capped at 300 s. Bound observer/count/
   clock/probe overhead using separate controls, and confirm no full transcript
   or count/observer code in primary runs. Do not silently exceed about two
   supervisor days; report partial results/revised estimate if necessary.
6. Prepare F separately into a fresh private output, then copy its own artifacts
   and c1-fixtures.json into a validated full `--out/extra` tree containing
   payloads.json/title.json. Run `tests/orbis/run.py --no-build --only c1
   --c1-plan PRIVATE_PLAN --out PRIVATE_OUT` to pack the explicit commands and
   build the supervisor's image. With an already current image, use both
   `--no-image --typed`. Commands swap the staged original userspace system
   tree only for dynamic/init legs using the existing helper. All debug XI
   knobs and kern.coredump are saved/restored per attempt on success, failure,
   timeout and handled signals. The inner timeout precedes the transport
   deadline. VM loss/SIGKILL cannot execute traps: discard that session and
   reboot before further measurements. Private c1-attempts.jsonl preserves
   every raw frame, valid result or invalid reason with mode 0600. A successful
   `--only c1` run returns the normal partial status 5, not a full gate pass.
7. Collect the three alternating TCG/HVF sessions, ten retained repetitions
   per valid cell, balanced AB/BA and FP ordering, two untimed warmups and
   macOS compute controls between guests; shut down one VM before the next.
   Collect three separate count runs, compile/observer diagnostics, pending-X
   lock diagnostics, and full differential checks. Contention still needs the
   approved two-thread disjoint-cold-chain fixture/API; init-thread join is not
   a lock-contention measurement. Keep invalid attempts, including timeouts.
8. Collect M0.1-shaped no-draw UI/gameplay/title/boot inputs and causal paths,
   memory/cache evidence and exit/kernel bounds in separate serial runs.
   Feed sourced intervals to c1_project.py, budgets 33.3 then 16.7 ms, no new
   early-stop threshold. Leave unavailable gameplay, real arm64 XI, boot owner
   criterion and decision-relevant bounds explicit. At most two additional
   sessions for justified drift/threshold ambiguity, then inconclusive.
   Supervisor reviews the report and owner disposition; no worker closes beads.

Portable validation, all scratch under /private/tmp/m2t2/H:

```sh
TMPDIR=/private/tmp/m2t2/H PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis -p test_c1.py
TMPDIR=/private/tmp/m2t2/H PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis -p test_xlate_trace.py
TMPDIR=/private/tmp/m2t2/H PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s tests/orbis -p test_run.py
TMPDIR=/private/tmp/m2t2/H RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m2t2/H/portable-target cargo test --offline --locked --manifest-path runtime/orbis-xlate/Cargo.toml --lib -p xi-abi -p c1run -p c1gate
```

The C1 tests use invented records/ELFs. The existing xlate-trace suite also
assembles/links own fixtures when its pinned tools/SDK are available; it never
builds an engine/kernel or runs a guest. The shell test replaces sysctl,
dtrace, timeout and hash commands with shims and checks restoration after
success, timeout, partially failed setup and TERM. It never touches host sysctls
or launches a VM. The actual backend adapter, FreeBSD probes/layouts and full
gate still need supervisor validation. Beads could not open the shared Dolt
store (`openat LOCK: operation not permitted`); no issue was claimed/updated/
closed, no remote sync occurred and no commit was made.

## c1run diagnostic locks and contention

The c1run key=value parser accepts diagnostic lock records
`locks_at_exit_*` and `locks_after_drain_*`, schema `openprospero.c1-lock.v2`.
Each encodes the same 106-row numeric payload as XI C1_LOCK, with explicit
completed-acquisition scope, drained/empty/saturated flags. Primary records must
keep locks UNMEASURED and contain no lock snapshots. Diagnostic records must
provide both complete versioned snapshots. All three lock distributions are
validated, including saturated counters and empty entries. At-exit is authoritative;
after-drain is retained as an alternate. Nested holds and shared snapshots are
never added. See `runtime/orbis-xlate/c1run/README.md` for the exact wire layout.

Workload 9 (`contention`) uses c1run schema 2 and exactly two approved host
threads sharing one Vm/JitBackend. Per-thread phase/call/instruction records use
`thread_0_*` / `thread_1_*`; compile/observer phase snapshots remain process-wide.
Barrier timestamps must precede both STARTs. Joint duration is max(END)-min(START),
never the sum of thread intervals. Both checksums/work and all phase deltas are
validated. The shared lock snapshots occur once per process. Ordinary schema-1
primary cells remain single-threaded. Keep separate diagnostic plans for workload
9; the existing sparse XI plan rejects it before a VM run.
