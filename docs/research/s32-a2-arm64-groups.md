# S32 A2: translated groups on arm64/HVF

2026-11-09, branch `spike/s32-a2`, based on A1 at `f8995ea0`. This implements the
owner's arm64-first runner decision. It is a prototype and a supervisor handoff.
The live-capture sections below record the supervisor's measured runs; subsequent
repairs have host validation only. The worker ran host tests only: no kernel or
image builds, no VMs, no x86jit changes, no shared FreeBSD source/object writes.
The supervisor files the A2 bead. `bd prime` could not open the shared Dolt LOCK
in this worker's sandbox; no issue was created or closed here.

## Entry point and isolation

The supervisor can queue one command on the arm64 Mac, with the usual prebuilt
arm64 world and the serial queue's ownership of the shared FreeBSD build tree:

```sh
A1_ACCEL=hvf python3 tests/orbis/run.py --arch arm64 \
  --only xlate --only m3t2 --only m3t3 \
  --out /tmp/s32-a2-job --oracle /tmp/s32-native-oracle.json
```

Start small with `--only xlate_min`, then `--only xlate_regs`, then
`--only xlate_sig_edit`. Repeated `--only` uses the runner's existing group/image
aliases and dependency closure. M3t-1 belongs to the existing `xlate` group;
`m3t1` is not a new group alias. No selection defaults to those three translated
groups, not the full amd64 gate. Other groups are rejected.

For review without building or booting:

```sh
python3 tests/orbis/run.py --arch arm64 --only xlate_min \
  --out /tmp/s32-a2-plan --plan-only
```

`--prepare-only` builds/stages the job but does not boot it. Execution requires an
arm64 Mac. Each invocation requires a fresh private output directory outside
source, worktrees, shared object trees and x86jit. It uses mode 0700 and a private
umask. Source is snapshotted using A1's helper; generated headers, runtime links,
Cargo objects, fixtures, image, EFI vars and temporary files stay in that output.
The supervisor's kernel build still uses the established shared FreeBSD source
and object tree, as A1 does; it requires the arm64 world to exist already.

The private snapshot invokes `tools/build/build.sh --arch arm64 kernel`, the
runtime builder with `--arch arm64`, `tools/build/mkimage.sh --arch arm64` with an
explicit private image directory, and `tools/qemu/run.sh --arch arm64`. These
commands are recorded in `commands.json`. `ACCEL=hvf`, `CPU=host`, and `SMP=8` are
explicit. `A1_ACCEL` accepts plain `hvf` only; neither EnTSO nor TCG fallback is
selected. Inherited `RESULTS`, `RESULTS_CONTROL`, retail-disk configuration and persistent
image writes are removed from the child environment; `RESULTS` is then set to
the private job's `results.log`. Build steps do not inherit
`MEM`; boot defaults to 8G and allows an explicit `MEM`.

## Capture and verdict path

The arm64 QEMU runner keeps PL011 as its console and attaches a dedicated
`virtio-serial-pci` controller with a non-console port 1 for `RESULTS`.
FreeBSD's `virtio_console`, built into `OPENPROSPERO_ARM64`, exposes `/dev/ttyV0.1`.
The amd64 COM2 path remains unchanged. A boot-time `rc.local` dispatcher runs bounded,
noninteractive steps, verifies the arm64 machine and strict-exec setting, makes
the Sony jail as A1 does, and powers off after completion. It invokes the same
xlate/M3t observer commands with native calls removed. A failed payload is still
sealed; it cannot bypass the host verdict by exiting early.

Every step uses `run.framed_command(..., capture=True)` and the existing
`F3-CAPTURE-GZIP-BASE64-1` envelope. Stdout and stderr are spooled before sending.
The host requires the expected unique nonce/frame, gzip CRC/length and end seal,
and whole-job completion on `results.log`. The guest waits for the character
device, holds it open on fd 3, configures raw output, and sends only framed
captures and the completion marker there. Setup diagnostics and kernel/syslog
output remain on PL011. Results decoding permits no surrounding syslog or
chatter. Historical PL011 replay requires explicit `legacy_console=True`;
it cannot serve as a live transport fallback. A bounded selector loop drains PL011 and terminates
the private QEMU process group on failure/deadline. Kernel panic, missing frame,
corrupt capture, or failed guest evidence yields FAIL.

Decoded captures remain private in `capture-N.txt`, M3t-1 local cell verdicts in
`verdict-N-translated.txt`, calibrated verdicts in `verdict-N.txt`, failures in
`error-N.txt`, replayed observer captures in `oracle-N.txt`, plus `results.log`, `console.log`,
`checks.json`, and `checks.txt`. There is no architecture-dependent replacement
for the semantic verdicts: raw checks use `xlate_trace.verdict`, signals use
`xlate_trace.m3_verdict`, and lifecycle uses `m3t3_observer.verdict`. M3t-2 native
replay uses its existing observer verdict, including its current M3t-3 blocker.
The raw census, placement and startup-selftest validation receive an explicit
host architecture so arm64 host mappings are checked against A1's high host
reservations. Guest state comparisons remain unchanged. The amd64 defaults,
commands, build recipes and COM2 gate remain unchanged.

Exit 0 means successful planning/preparation only. A successful execution returns
5 (partial platform run); FAIL returns 1. NOT EXERCISED never becomes a passed
check or full-matrix acceptance.

## What is selected

| Scope | arm64 disposition |
| --- | --- |
| Static translator/JIT smoke | Run on HVF. |
| Raw xlate single-thread fixtures | Always evaluate authored stdout/status/syscall/trap invariants, CONFIG/STATS/registration/placement/census, and the `xlate_min` local startup selftest. Native1/native2 calibration, differential and the selftest differential use a matching archived oracle, otherwise NOT EXERCISED. |
| `xlate_thr`, `xlate_thr_churn`, `xlate_thr_last` | Run translated invariants and existing per-thread evidence under FullTso; replay native comparison separately when available. |
| M3t-4 `xlate_rfork_mem` | Run the bounded authored shared-child selfcheck and A1 CONFIG/STATS/failure checks through sealed A2 capture. |
| `xlate_va`, `xlate_band_exec`, `xlate_hole_exec` | NOT EXERCISED: fixtures assert amd64 translator-reservation behavior; arm64 reserves host memory above the guest span. |
| `xlate_bench` | NOT EXERCISED: needs a contemporaneous native timing leg; cross-machine stored timings cannot measure arm64 translation overhead. |
| Original-library xlate variants | NOT EXERCISED: no private firmware is staged by A2; their current driver also uses amd64 layout witnesses. |
| M3t-1 raw exact/edit/nested/shadow/coherence | Evaluate fixture selfchecks and CONFIG/STATS separately per tier, then local delivery/state/tier proofs per cell. Replay the native pair for the calibrated differential. Only the native comparison is NOT EXERCISED without an archive; local evidence failures still FAIL. |
| M3t-1 async/wait | Run existing translated tier/cell proofs under FullTso; native comparison still requires an archive. |
| M3t-1 fatal SIGSEGV variants, including `signal_frame` | NOT EXERCISED: fatal-site witness reads an amd64 host trapframe; an arm64 equivalent witness is not established. |
| Public M3t-1 variants | NOT EXERCISED: private firmware/public wrappers are not staged by this authored-fixture job. |
| M3t-2 translated automatic legs | Run authored raw interpreter/block/region and image-specific chain/helper/compile-deferral tiers with the existing independent observer. Public/original legs require artifacts not staged here. |
| M3t-2 native legs | Replay matching native observer capture, otherwise NOT EXERCISED. Public/original artifacts not staged by this job cannot bind a trace. |
| M3t-2 controlled/external drivers | NOT EXERCISED: require actual-boundary rendezvous/driver evidence. |
| M3t-3 exact/resources/signals, interpreter and block | Run existing independent lifecycle observer/verdict and bounded reaper. Native legs are replayed separately when bound, otherwise NOT EXERCISED. |
| M3t-3 peers, including held632/block | Run required interpreter/block legs through the existing lifecycle observer and bounded reaper. Deferred tiers remain deferred. |
| M3t-3 default exec matrix and missing-translator/postcommit cases | NOT EXERCISED: driver includes a native Sony destination, and default matrix actually executes it. Replay cannot substitute an in-process native exec transition on arm64. |
| M3t-3 exec/unselected | Run interpreter/block refusal cases; that driver branch does not install the native Sony destination. |
| M3t-3 non-core tiers, public callbacks, timed fault/child-rebuild drivers and original thread-suspend lifecycle obligations | Preserve deferred/NOT EXERCISED reasons; no acceptance manufactured. |

The independent M3t-3 reaper is native **FreeBSD** code, not a native Sony leg.
Its existing C body is reused with an explicitly preincluded FreeBSD arm64
syscall shim and arm64 startup assembly. The amd64 helper is unchanged. The new
adapter cross-compiles on the host; its runtime behavior still needs supervisor
measurement. Existing reaper ownership/cleanup host tests continue to apply to
its shared body.

## Oracle archive and one-time Mac TCG recording

`oracle_trace.py` wraps the existing capture text in a small JSON archive:

```text
schema: orbis-native-oracle-1
arch: amd64
accel: kvm | tcg
revision: revision actually used by the source run
recorded_at: UTC archive creation time
artifacts: { authored_image: SHA256 of that staged executable }
captures: { key: existing gzip/base64 envelope containing native capture text }
```

XL keys are image names. M3t-2/M3t-3 keys are
`group:image:native[:argument]`. XL entries retain native1/native2 stdout hex,
status, PID/TID, event rows and observer status; translated rows are removed.
A raw group capture is retained whole under each selected image key, preserving
its original process relationships. Observer captures retain their original
header, rows and seal. Recording checks the staged translator is amd64, rejects
incomplete frames and malformed native evidence, and records the actual fixture
hashes. The original XL grammar has no in-guest fixture digest: its association
requires the preserved source run directory and staged artifacts to be unchanged
since image creation. Do not record from a reused/mutated output directory.
M3t-2/M3t-3 additionally require their in-capture artifact digest to match. Observer archives are validated using the existing native verdicts.
The caller supplies the source run's actual accelerator/revision; these fields
are provenance declarations, not measurements inferred from a console banner.

Prefer an intact saved amd64 gate over a new VM run. The full Mac TCG gate
at `~/src/orbkit-dev/obj/check/20261109-105830/orbis` already contains XL,
M3t-2 and M3t-3 native evidence from
`09c917fdd562b6c7dbacfdb7eb40b5ea69cdc2f4` (x86jit `e0be30d`). Its top-level
`results.log` and `extra/root/orbis` have the same evidence layout as an
explicit `run.py --out` run. No rebuild, VM, move or modification of that
directory is needed:

```sh
umask 077
PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/oracle_trace.py \
  --run "$HOME/src/orbkit-dev/obj/check/20261109-105830/orbis" \
  --accel tcg --revision 09c917fdd562b6c7dbacfdb7eb40b5ea69cdc2f4 \
  --out /Volumes/Dane/orbkit-dev/private/s32/a2-native-gate-09c917fd.json
```

This reads preserved evidence and creates a new mode-0600 private file with
exclusive creation. It does not execute a guest. Pass the resulting path with
`--oracle` to A2; fixtures must still match their recorded executable SHA256.
The 2026-11-09 worker's sandbox blocked the final private-file write; the dated
findings below distinguish the validated candidate from an archive actually
saved on disk.

Record the actual source revision even for an older saved Mac TCG run. The archive command only reads
existing results and artifacts; it never starts a guest or invents a native leg.
A complete native leg can be retained even when a translated semantic check in
the original run failed. Global loss/corruption and malformed native legs are
rejected. Keep all traces private and outside Git; transfer the archive to the
Mac using the supervisor's normal private artifact workflow.

Replay validates metadata, envelopes and native-only identities before launch.
A missing entry or a different authored executable hash gives NOT EXERCISED
with that exact reason. Invalid supplied archive data fails preparation. The
native and translated traces are parsed in separate host process namespaces;
identical numeric PIDs across machines are valid. The existing verdict receives
the recorded native objects without rewriting their IDs, timestamps, register
state, stdout, status or payloads. A failed recorded calibration remains a failed
calibration. Replaying a native observer leg labels it as amd64 replay; it never
claims native execution happened on arm64.

## Validation and remaining measurement

Host coverage exercises existing selection closure, FullTso threaded selection and native omissions,
plain-HVF environment/commands, private-output freshness, shell syntax, compressed
frames, incomplete captures, native extraction/replay, overlapping cross-host
PIDs, wrong artifact hashes, CRC/truncation, missing-oracle partial results, and
raw/M3t-1 verdict reuse. Reaper source/assembly is cross-compiled without a
sysroot. Existing selection, capture, xlate and M3t observer suites are also run.

Validation: 21 A2 tests pass; existing suites pass 232 xlate tests, 48 runner
tests, 43 lifecycle observer tests, 42 suspend observer tests, 12 selection tests,
10 signal-witness tests, 12 signal-gate tests (one optional private replay
skipped), and 13 capture-transport tests (one optional private capture replay
skipped). No target platform result is included in these host counts.

The supervisor must measure the queued small xlate/signal legs, then the
single-threaded lifecycle legs, preserving private captures for any remaining
architecture-sensitive verdict failures. No target PASS counts are claimed by
this note. Threaded legs are now selected at pin 34ceea8; target acceptance still requires
fresh independent observer evidence, as described in the integration section.

## First live A2 capture: host-only diagnosis and repair

The supervisor's `a2-xlate-01` log reported 1 PASS, 44 FAIL and 33 NOT EXERCISED
without `--oracle`. All 45 executed steps are present in `console.log`, on
PL011, with valid sealed gzip/base64 data. Step 0 has no surrounding syslog;
each of the other 44 has kernel syslog copies after BEGIN and before the
envelope. Passing that whole frame to the strict envelope decoder caused all
44 generic errors before oracle lookup or guest verdict evaluation. This was
neither a missing COM2 results file nor a compression mismatch. The reader now
extracts one envelope, accepts only complete kernel syslog lines outside it,
and leaves its interior/CRC/seal validation unchanged. Failures identify the
capture/evidence/oracle phase and retain exceptions in private `error-N.txt`.

The old no-oracle branch also skipped raw fixture and local selftest validation,
and treated M3 native-calibration errors as a proxy for translated results.
New explicit local verdicts reuse the same fixture, XI and exact-state checks.
Only the calibration and comparison rows depend on the archive. Missing entries
and fixture SHA256 mismatches retain precise NOT EXERCISED reasons. Corrupt
captures, timeouts, failed fixture invariants and missing required local witness
records still fail even when no archive exists.

Offline replay of the saved captures passes `xlate_min` and `xlate_regs` authored
checks, CONFIG/STATS/census, and the `xlate_min` local selftest. Their native
calibration/comparison rows are NOT EXERCISED. The replay also exposes a real
`xlate_rdtsc` status 71 (RDRAND exhausted its ten retries), independently of its
valid runtime proof. Raw fatal data-abort fixtures retain arm64's native lower-EL
exception class 0x24; local checks validate that field for those named fixtures
instead of requiring amd64 page-fault trap number 12. Guest fields are not
rewritten for native comparison.

The saved M3 captures contain completed fixture markers and successful frame/417
boundaries but no runtime `deliver`, `resume`, `recover`, `path` or `profile`
records. Local fixture and CONFIG/STATS results are reported independently;
strict exact-state/tier checks remain red with those missing-witness reasons.
A1 checked authored markers plus frame/417 counts, so its 9/9 result did not
establish the stronger A2 matrix. The runtime witness source was not changed in
this repair, and a new VM run is required to establish those witnesses.

The optional host regression `Replay.test_a2_xlate_01_min_and_regs_replay` reads
only the saved plan, nonce and console, runs the actual A2 evaluator, and writes
decoded/check files to a temporary directory. Set
`A2_XLATE_REPLAY=/Volumes/Dane/orbkit-dev/private/s32/a2-xlate-01` when running
`test_arm64_groups`; no private traces or binaries are copied into Git.

Repair validation used `python3 -m unittest` with `TMPDIR` inside this worktree
and the saved-artifact replay enabled: A2 28 PASS / 1 compiler test skipped;
related suites 414 PASS / 7 skipped. The related suites were `test_xlate_trace`,
`test_run`, `test_capture_transport`, `test_selection`, `test_m3t1_witnesses`,
`test_m3t1_full_gate`, `test_m3t2_observer`, `test_m3t3_observer`, and
`test_m3t1_fixtures`. Temporary unittest loaders excluded six compiler-invoking
tests before execution to honor the no-build instruction; the other two skips
were optional private replays unrelated to A2. The temporary directory/loaders
were removed afterwards. `git diff --check` passed. No builds, VMs or commits
were performed; the shared Dolt LOCK remained sandbox-inaccessible.

## Second live A2 capture: all 84 failures classified

2026-11-09, repair based on `a915d74a`. The supervisor ran
`A1_ACCEL=hvf python3 tests/orbis/run.py --arch arm64 --only xlate` on the Mac.
Private evidence is `/Volumes/Dane/orbkit-dev/private/s32/a2-xlate-02.log`
and the sibling `a2-xlate-02/` directory: `checks.json`, `arm64-plan.json`,
`arm64-nonce`, `console.log`, decoded `capture-N.txt`, and local
`verdict-N-translated.txt`. These are authored-fixture artifacts; none is copied
into Git. This repair reads no retail kernel or Sony binary.

Offline evaluation of the sealed console reproduces **154 PASS, 84 FAIL,
121 NOT EXERCISED**, with no archive supplied. Every failure belongs to exactly
one row below. The three ordinary tiers are interpreter, block and region.

| Count | Failed checks and tiers | Recorded reason | Component and disposition |
| --- | --- | --- | --- |
| 1 | `xlate_rdtsc/translated` | `RDRAND exhausted 10 retries` | Our arm64 `HostCpuSource::read_random` unconditionally returned `None`. Fixed to obtain host entropy. |
| 19 | `coherence/{rewrite,remap,reprotect}` × three tiers (9); `edit/state` × three (3); `shadow/action-mask` × three (3); `shadow/reset-dfl` × three (3); `s28/frame` block (1) | `M3 missing runtime delivery import before 417` | Our runtime compiled out the direct M3 witness REPORT bridge on arm64. Fixed the guard; the historical evidence remains FAIL. |
| 9 | `nested/{altstack,same-ast}` × three tiers (6); `shadow/nodefer` × three (3) | `M3 build before prior delivery import` | Same missing REPORT15, detected earlier when a second guest frame is built. Same transport repair. |
| 55 | Every `exact` cell below × interpreter, block, region, compiled-helper and lifter-fetch | `M3 unexpected/missing guest signal or recovery boundary; M3 missing runtime delivery import before 417` | Missing REPORT12 leaves recovered host faults unpaired, plus missing REPORT15. Transport repaired. Additional native-host and tier/path obligations remain unproven; see below. |
| **84** | **All recorded FAIL checks** | | |

The eleven exact cells are `load`, `store`, `rmw`, `vector`, `x87-helper`,
`split-store`, `rep-progress`, `retry`, `fetch-straddle`, `deadflags-load`, and
`deadflags-rmw`. The existing verdict enumerates all eleven in each of its five
profile runs, including the companions of the specially targeted helper/fetch
cell. A run-wide signal-accounting error propagates to all eleven cells; it is
not evidence of eleven independent engine faults. The classification retains
all 55 rows rather than counting only the specially targeted cells.

`capture-53` is coherence, `55` exact, `59` edit, `61` nested, `63` shadow,
`71` reset-dfl and `75` s28. All nonfatal M3 fixture runs exit zero and pass
their authored selfchecks. Reset-dfl exits 158, its expected fatal SIGUSR1
outcome. All these runs independently pass CONFIG/STATS/registration/census
checks. A1's fixture markers and frame/417 checks cover that narrower success;
they do not establish runtime delivery imports, imported continuation state,
classifier recovery, or executed tier identity.

### Entropy repair and guest semantics

`runtime/orbis-xlate/xlate/src/cpu.rs` retains amd64's single hardware
RDRAND/RDSEED attempt. On arm64 each valid 16-, 32- or 64-bit request now calls
native `arc4random_buf` for exactly that operand's bytes. This is FreeBSD libc
in the translator and Darwin libc in the Mac host tests, not a guest syscall.
FreeBSD's native `getrandom`, `minherit` and related libc initialization calls
are already in the XI native census allowlist; no observer exception is added.

Invalid widths still return `None`. A completed fill returns `Some`, including
when the random value is zero. The OS interface either fills the entire buffer
or terminates, so there is no short fill treated as success, deterministic
fallback, retry loop, or entropy value in diagnostics. The engine still owns
CF, the other five cleared status flags, preservation of upper bits for a
16-bit destination, and zero extension for 32-bit destinations. A host CSPRNG
does not reproduce hardware entropy-exhaustion timing; successful CF on each
request is permitted by the guest instruction contract. Calls occur during
guest execution, outside the host signal callback. No TSC policy changes.

### Missing witness transport, not missing arm64 provider names

`m3_witness::report` previously called `sys::report` only under
`target_os = "freebsd" && target_arch = "x86_64" && !test`. The arm64 branch
discarded the payload even when `XI_START_M3_WITNESS` was enabled. The bridge
now uses the existing tagged raw FreeBSD syscall on either architecture.
Ordinary profiles still emit nothing. Kernel report admission, owner/pointer/
size/sequence checks and synchronous borrowed snapshots are unchanged.

| Runtime reports | Observer evidence and actual boundary |
| --- | --- |
| 12 RECOVERED | A successful classifier callback supplies recovery kind; `recover` is emitted only after the matching successful host return. |
| 13 EXIT, 18 PATH, 19 PATH_SITE, 20 POLICY | Owned engine fault path, tested RIP and actual profile; EXIT also supplies validated fetch-policy refusal. |
| 14 RESUME | Actual re-exported CPU after successful guest 417 import; supplies `state resume`. |
| 15 DELIVER | Actual handler-entry import after SIG_DELIVER, with its admission sequence; supplies `deliver`. |
| 25 COMPILED_UNIT | Published compiler product range; supplies `m3-unit` for independent compiled identity checks. |

The bridge also enables the existing async/suspend producers that use it;
this does not exercise those deferred A2 legs. Dispatch reports sent directly
through `Forwarder::report` were already architecture-independent. In particular,
Interrupted's REPORT13 still produced some interpreter `profile` rows in the
saved nonfaulting cells. This limited evidence does not supply the missing
delivery, continuation, fault-path or recovery reports.

The source/probe audit found no missing kernel emission to add:

- `sce_xi_host_signal_arm64.c` defines and fires `m3__host` after callback
  publication and `m3__hostreturn` after validated native restore, with exactly
  the amd64 token/reason/generation and token/error meanings.
- Shared `orbis_xi_sendsig` fires `m3__frame` after successful frame copyout;
  shared `sce_xi_sigreturn` fires `m3__context` after the committed guest return.
  The saved arm64 captures contain all those corresponding rows.
- Shared `sce_xi_signal.c` emits `m3__admit` and shared `sce_xi.c` validates
  reports and emits `m3__runtime`. `__` becomes `-` in the SDT probe name on
  either host: the observer's provider remains `sce:xi::m3-*`.
- `m3__resume` in the amd64 native signal path samples a restored **native x86**
  machine. Translated continuation state on either host comes from REPORT14;
  firing that native probe on an ARM trapframe would misrepresent its meaning.

No duplicate kernel probes, alternative providers, observer edits, synthesized
rows or fixture-output substitutions are introduced.

### Remaining architecture evidence and attribution

The old captures cannot prove that the repair makes any M3 cell pass: they
contain no `deliver`, `recover`, `path`, `fetch-refuse`, `state resume` or
`m3-unit` evidence. A fresh authorized supervisor run is required. In particular:

| Evidence from capture 55, repeated in all five profiles | Meaning and likely component |
| --- | --- |
| 11 native host signals `(SIGBUS=10, code=12, trapno=0x24)` and 11 projected guest signals `(10,12,12)` per run; every host token has a successful host-return | At the second-run revision, `_m3_signals` accepted amd64 host trap numbers 12/14 only. This was our host-observer architecture assumption, not an x86jit guest fault or missing kernel provider. The third-run repair below distinguishes native abort evidence without relabelling it as x86. |
| `x87-helper` has two host fault/return pairs but one guest frame, trap 12/error 4 | An extra speculative decoder read can recover before the real helper access. The existing observer explicitly permits multiple recoveries per admission, but neither callback's `fixup`/`landing` identity was recorded. Our missing witness bridge is established; the eventual helper/caller identity is owned by x86jit and must be measured after repair. Two host faults alone do not establish a guest x87-state bug. |
| `fetch-straddle` has no host callback, one guest frame, trap 12/error 20, SIGBUS/code 12 | Consistent with the existing checked cross-page fetch refusal before a host access. REPORT13's refusal and PATH records were discarded. Missing refusal evidence is ours; the lifter's exact path and first-unavailable byte belong to x86jit, with our map query supplying policy/PTE evidence. No fake host recovery or compiled-execution credit is added. |
| Other exact cells have one host pair per admission; load/rmw/vector/retry/deadflags have error 4, store/split-store error 6; selfchecks pass | Compatible with projected read/write faults, but no recorded FaultMetadata path proves interpreter/block/region/compiled-helper execution. A requested profile or successful compiler product cannot replace this proof. Engine fallback or wrong helper/caller evidence, if exposed by the next run, remains an x86jit question. |

No native oracle was supplied, so these artifacts cannot establish a
cross-architecture x87 register/FP-state or fetch-straddle differential. None
is declared equal or passed here. Native host-abort class is a confirmed
architecture difference; the helper/fetch observations are precisely bounded
unresolved evidence, not invented semantic divergences.

### Host regression coverage and validation

`Replay.test_a2_xlate_02_failure_classes_remain_strict_on_old_evidence` replays
the complete saved plan/nonce/sealed console through the real A2 evaluator.
It asserts the complete 154/84/121 census, every failure-reason group, one
representative entropy/delivery/nested/recovery cell, independent passing
fixture/runtime checks, and the exact helper/fetch/native-abort observations.
Use `A2_XLATE_02_REPLAY=/Volumes/Dane/orbkit-dev/private/s32/a2-xlate-02`.
The historical capture must still fail; new runtime witnesses are never
fabricated to turn an old capture green.

Rust tests exercise the real arm64 host source for both random kinds and all
three operand widths, then execute those instructions through interpreter and
JIT to check CF, cleared status flags, and register-width semantics. A test
report sink checks gated recovery/exit/delivery/resume payloads, and the actual
417/immediate-delivery dispatch test checks resume-before-two-delivery order.
Test profile/report state is thread-local to keep parallel host tests isolated;
production uses the existing process-wide atomic gate and raw syscall.
Python source checks cover each host's kernel provider definitions and prevent
the FreeBSD report bridge from acquiring another architecture-only guard.

Validation on the Mac: **444 Python tests passed, 8 skipped** (452 total),
including both A2 saved-capture replays. Suites: `test_arm64_groups`,
`test_xlate_trace`, `test_run`, `test_capture_transport`, `test_selection`,
`test_m3t1_witnesses`, `test_m3t1_full_gate`, `test_m3t1_fixtures`,
`test_m3t2_observer`, and `test_m3t3_observer`. A temporary unittest loader
skipped six compiler-invoking tests to honor the no-build instruction: reaper
cross-compilation, static/dynamic fixture linking, two C handler checks, and
native observer typechecking. The other two skips are optional unrelated
private replays. No test failure was suppressed.

Cargo passed **170 translator tests and 2 ABI unit tests**, using:

```sh
TMPDIR="$PWD/.tmp-a2-tests" \
CARGO_TARGET_DIR="$PWD/.tmp-a2-tests/cargo-target" \
RUSTC_WRAPPER= CARGO_BUILD_JOBS=4 RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15 \
XLATE_X86JIT_COMMIT=e0be30d79db52b52a7b6c631512ac705d5e7c827 \
XLATE_SIGNAL_SAFE_EXIT_CONFIRMED=e0be30d79db52b52a7b6c631512ac705d5e7c827 \
X86JIT_DIR="$HOME/src/unemu-org/x86jit-pins/e0be30d" \
cargo test --offline --locked --manifest-path runtime/orbis-xlate/Cargo.toml \
  -p orbis-xlate -p xi-abi --lib
```

Python also used this worktree-local TMPDIR. The temporary directory, test
loader, Cargo test products and temporary x86jit link were removed afterwards.
`git diff --check` passed. No kernel/image/runtime build, VM, commit, x86jit
edit, shared FreeBSD source/object access, or other worktree edit occurred.
`bd prime` and attempted `bd create` could not open the shared Dolt database
(`openat LOCK: operation not permitted`); no bead was created, changed or closed.
The supervisor retains live validation and tracking of the unresolved strict
host-observer architecture check.

## Third live A2 capture: host recovery and S28 observer repair

2026-11-09, source baseline `fcb30b4a`, branch `spike/s32-a2`. The Mac HVF
run in private `a2-xlate-03.log` and `a2-xlate-03/` recorded **170 PASS,
56 FAIL, 133 NOT EXERCISED**. No native archive was supplied. The unchanged
saved console has been replayed through the repaired evaluator; no private
trace, executable, or state dump is added to Git.

| Original count | Classification | Repair and saved-evidence result |
| --- | --- | --- |
| 55 | All eleven exact cells in each of five profiles fail the run-wide `M3 unexpected recovery host signal` check. The 11 host faults per profile have SIGBUS/code 12, EC 0x24; guest frames retain x86 trap 12 and their original read/write/fetch errors. | Our amd64-only observer assumption. Host expectations now use `Run.host_arch` and the owning cell/admission. Five `fetch-straddle` cells pass their already recorded policy refusal. The other 50 cells are NOT EXERCISED for missing raw ESR/FAR, as explained below. |
| 1 | `s28/frame block` lacks both its execution profile and FaultMetadata path. | Our observer starts at admission, after REPORT19/18/13. Initialize S28 at the first actual PATH_SITE report, before its payload is consumed. The saved run still FAILs for missing path evidence; it cannot acquire the records retrospectively. |

The resulting offline census is **175 PASS, 1 FAIL, 183 NOT EXERCISED**.
These are saved-evidence verdicts, not a new VM result. The 55 original
failures were not 55 independent engine errors. All guest signal numbers,
si_codes, fault addresses, trap/error fields, registers, FP/vector state,
delivery imports, CONTEXT returns and queue checks retain the same comparison
rules as amd64. A future native archive must still match exactly.

### Native fault mapping and strict rejection

Primary sources read locally, without modifying the shared FreeBSD tree:
`sys/arm64/arm64/trap.c:data_abort` (lines 271–424) selects execute for an
instruction abort, otherwise read/write from WnR (cache maintenance is a read),
then calls `vm_fault_trap` and stamps **EC** as si_trapno and **FAR** as
si_addr. `sys/vm/vm_fault.c:vm_fault_trap` (lines 743–811) maps a missing VMA
to SIGSEGV/SEGV_MAPERR `(11,1)`. Protection failure selects legacy
SIGBUS/UCODE_PAGEFLT `(10,12)` or SIGSEGV/SEGV_ACCERR `(11,2)` according to
ABI/osrel and `prot_fault_translation`. `sys/arm64/arm64/pmap.c:pmap_protect`
(lines 4782–4791) removes PTEs for PROT_NONE. Thus a protected VMA can produce
a **translation** abort and guest P=0 together with SIGBUS/code 12; neither
EC nor DFSC alone determines si_code. The saved third run measures that legacy
protection policy, not SEGV_MAPERR.

The observer pairs every host token, successful return and recovery with the
owning next guest admission, including both x87 callbacks. Its arm64 host
signal/code must equal the owning guest memory fault's supported VM-policy
pair, and native si_addr must equal both guest fault addresses. It does not
replace the guest trap number with EC.

| Authored cell/access | Guest x86 error | Allowed native EC / WnR | Allowed fault status and host signal/code |
| --- | --- | --- | --- |
| `load`, `rmw`, `vector`, `x87-helper`, `rep-progress`, `retry`, `deadflags-load`, `deadflags-rmw` | 4 for absent PTE; 5 for present permission fault | Lower-EL data abort 0x24, WnR=0. RMW faults on its read; REP faults on its source read. | DFSC 4–7 for P=0, 13–15 for P=1. PROT_NONE/protection: `(10,12)` or `(11,2)` under the owning frame's policy. Unmapped: `(11,1)`, P=0 only. |
| `store`, `split-store` | 6 or 7 | Lower-EL data abort 0x24, WnR=1 | Same status/policy mapping, with the exact owning fault byte. |
| A recovered fetch, if present | 20 or 21 | 0x24/WnR=0 for lifter byte reads, or lower-EL instruction abort 0x20/WnR=0 | Same status/policy mapping. The captured `fetch-straddle` uses validated policy refusal instead and must have no host recovery. |

New arm64 captures emit `host-abort token esr far` from the actual native
trapframe at `m3-host`, only for HOST_FAULT. ESR/FAR remain native evidence;
no kernel or x86jit change is needed. Token ownership, ordering, duplicates,
late records and missing records are checked. The observer rejects same-EL
aborts, EC/access mismatches, wrong FAR, FnV, cache maintenance, table walks,
external/alignment/address-size faults, access-flag faults, and a DFSC/P-bit
mismatch. Only translation faults at levels 0–3 and permission faults at
levels 1–3 have the supported trap-handler/runtime projection here; no generic
SIGBUS or arbitrary abort exception is admitted. amd64 retains its existing
host trap-number policy and rejects arm64 host evidence.

**The third capture did not record ESR.** Its EC and si_addr tuples suffice to
remove the false architecture mismatch, but cannot prove DFSC, WnR or raw FAR.
The 50 recovering cells therefore carry the precise NOT EXERCISED reason
`missing raw host ESR/FAR evidence`. Tests supply explicitly synthetic raw
records separately; they never inject them into historical evidence to claim
a saved-run PASS. A fresh supervisor capture is needed for that proof.

### S28 initialization and host regression coverage

S28's first null load takes a checked engine path, so there is no preceding
native host callback to initialize the cell. The observer now initializes on
the first REPORT19 PATH_SITE, before REPORT18 PATH and REPORT13 EXIT. Native
frame/admission/host fallbacks remain. The cell validator accepts a compiled
checked-null path without a fabricated transfer site, and verifies the
authored null address, x86 trap 12/error 4 and SEGV_MAPERR. The old diagnostic
calling this a nonfaulting cell is replaced by the missing fault-path witness
diagnostic. Neither a compiler product nor a handler marker supplies execution
credit by itself.

`test_m3_host_recovery` runs every exact cell/profile against identical native
guest state on both host architectures, including double x87 recovery and
fetch refusal. It exhausts all 64 fault-status values for read/write/RMW/fetch
forms and the supported FreeBSD VM signal policies, and corrupts ESR, FAR,
signal metadata and token lifecycle records. `test_m3t1_witnesses` checks raw
native field capture and early S28 initialization; the existing S28 authored
positive evidence now models the actual checked-null path.
`Replay.test_a2_xlate_03_host_recovery_classes_and_s28_evidence_gap` replays
the complete saved console, asserts the new census and every exact-cell
classification, and feeds the recorded recovery streams to both host signal
observers (the amd64 observer must reject these arm64 tuples). Enable it with
`A2_XLATE_03_REPLAY=/Volumes/Dane/orbkit-dev/private/s32/a2-xlate-03`.

Validation: the broad Python run passed **452 tests, 8 skipped (460 total)**
across `test_arm64_groups`, `test_xlate_trace`, `test_run`,
`test_capture_transport`, `test_selection`, `test_m3t1_witnesses`,
`test_m3t1_full_gate`, `test_m3t1_fixtures`, `test_m3t2_observer`,
`test_m3t3_observer`, and `test_m3_host_recovery`, with all three A2 private
replays enabled. A temporary loader skipped the same six compiler-invoking
tests listed for the second repair; two unrelated optional private replays
were unavailable. After final tightening of the ESR and guest trap/error
checks and two additional focused cases, **88 tests passed, 1 skipped (89
total)** in the M3 recovery, A2 replay, exact-state, witness and full-gate
suites. This is 454 distinct passing Python tests across the two runs.

Cargo passed **170 translator and 2 ABI unit tests**, using the same offline,
locked command and pin environment recorded above, with
`X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/e0be30d`. All Python temporary
files and Cargo test products used a TMPDIR inside this worktree; that
directory and the temporary x86jit symlink were removed. `git diff --check`
passed. No kernel/image/standalone runtime build, VM, commit, x86jit edit,
FreeBSD source/object edit, or other worktree edit occurred. `bd prime`,
`bd search S32`, and attempted `bd create` could not open the shared Dolt
LOCK (`operation not permitted`); no bead was created, changed or closed.


## Integration and pin 34ceea8

2026-11-09, `spike/s32-arm64` based on `c4f42b85`: the clean upstream pin is
`34ceea86343accfe98edd210e90019acc5bc5ea5`. Its history retains `e0be30d`
syscall-exit evidence and `f620f57` allocation-free child stepping, then adds
`287061e` interpreter/helper/replay ordering (xj-0w3.6) and `34ceea8` child LOCK
RMW/CMPXCHG (xj-ir6.24). Reviewing `git diff f620f57..34ceea8 --
x86jit-core/src/vm.rs` confirms the retained lock-free Release RMW in
`ExitRequest::request_exit`, with cloning/dropping outside handlers. This
justifies the renewed literal signal-safety confirmation and lifecycle adapter
pin name; shutdown, explicit source IDs and syscall-exit contracts are retained.

`identity_vm` selects `MemConsistency::FullTso` through `c1_embed` on arm64 too:
plain HVF supplies no hardware TSO. The new final consistency argument on
`jit_abi::run_compiled` needs no local adaptation because we use `Vcpu::run`.
Child LOCK operations now execute, retaining cache-line/page-crossing and arm64
alignment refusals, MMIO/code-page exclusions and host-availability checks.
Diagnostics distinguish atomic alignment/unavailability from helpers. Faulting
stores no longer leave unwritten pages in `arena.written_pages`. Ordinary
child-step ordering remains upstream **xj-ir6.25**; no general shared-child TSO
claim follows from this pin.

A1 defaults and boot-probe authored preflight include `xlate_rfork_mem`, raw
threads and async/wait signals under plain HVF. A2 includes M3t-4 in `xlate`
(or `--only xlate_rfork_mem`) using the bounded A1 capture/verdict inside its
sealed envelope, and dispatches raw threads, async/wait, automatic raw M3t-2
and required M3t-3 peers through their existing observers. Ordering-only NOT
EXERCISED reasons are removed. Native calibration, private firmware, amd64
fatal-site witnesses, deferred tiers and controlled-driver requirements remain.
The merged report-admission test now recognises M3t-4's REPORT58 before checking
the unknown-report boundary. No live target PASS is claimed.

Host validation covers **558 distinct Python cases: 553 passed, 5 optional
private-evidence cases skipped**, plus **6 S32 packaging tests passed**. The
27-suite `PYTHONPATH=tests/orbis python3 -m unittest ...` run initially exposed
one stale report-boundary assertion; its corrected targeted rerun passed, as
did the final A1/boot-probe/A2/M3t-4 checks and new staging regression. Cargo
`test --offline --locked --workspace --all-features` passed **211 unit tests
and 1 doctest**; `check --offline --locked --workspace --all-features --target
aarch64-unknown-freebsd` passed. Both use `RUSTC_WRAPPER=`, `CARGO_BUILD_JOBS=4`,
`RUST_LIBC_UNSTABLE_FREEBSD_VERSION=15`, `X86JIT_DIR` pointing to the clean
`34ceea8` checkout, and both `XLATE_X86JIT_COMMIT` and
`XLATE_SIGNAL_SAFE_EXIT_CONFIRMED` set to the full pin. The cross-check also
uses build.sh's `RUSTFLAGS='-C target-feature=-outline-atomics'`; warnings are
that unstable flag and upstream runtime-symbol signatures. `git diff --check`
passed. No commit, kernel/image build, VM, x86jit edit or shared-tree write was
performed. Beads prime/ready/create remained blocked by the sandbox-denied
shared Dolt LOCK; no issue was created, changed or closed.

## Integration xlate-01: raw abort audit and host-only repairs

2026-11-09, `spike/s32-arm64`, starting at `b28ae4c3`. The supervisor's Mac
HVF run (`A1_ACCEL=hvf run.py --arch arm64 --only xlate`) recorded **195 PASS,
57 FAIL, 144 NOT EXERCISED**. Evidence remains in the private `s32/int-xlate-01`
directory and adjacent log. This section reports offline replay and source
inspection, not another target run.

### Every exact cell and host token

All five exact profiles have the same findings below. Every recovered FAR
equals both its host signal address and the owning guest frame's exact fault
address. No page rounding, access-range allowance or top-byte masking is
needed. All recorded host aborts are lower-EL data aborts, EC `0x24`, with
DFSC `7` (level-3 translation fault), valid FAR and A64 instruction length.
ESR.ISV is clear: these captures do not supply SAS/access-size evidence.
Existing FaultMetadata transfer-site/width checks remain required.

| Authored cell | Host evidence per profile | Guest error | Decision |
| --- | --- | --- | --- |
| load | One read abort, ESR `0x92000007` | 4 | Consistent PROT_NONE read; retain strict mapping. |
| store | One write abort, ESR `0x92000047` | 6 | Consistent PROT_NONE write; still reject a read syndrome here. |
| rmw | One read abort, ESR `0x92000007` | 4 | The read half faults before any write; do not infer WnR from the x86 instruction name. |
| vector | One read abort, ESR `0x92000007` | 4 | Exact FAR agrees; retain the existing vector/site checks. |
| x87-helper | Two separately owned read-abort tokens, both ESR `0x92000007` | 4 | Decode probing and the helper access each recover; both match the final fault address and remain accounted for. |
| split-store | One read abort, ESR `0x92000007` | 6 | Observer mapping bug: the precise store preflight can fault on its native read before the native write. |
| rep-progress | One read abort, ESR `0x92000007` | 4 | Consistent source read with authored partial progress; retain continuation-state checks. |
| retry | One read abort, ESR `0x92000007` | 4 | The initial fault is recorded before the handler repairs protection; no extra fault from the successful retry is substituted. |
| fetch-straddle | No host fault or host-abort token; owned fetch-policy refusal | 20 | REPORT13 refusal precedes a host transfer. Do not manufacture either an instruction abort or a data abort. |
| deadflags-load | One read abort, ESR `0x92000007` | 4 | Consistent read; retain exact flags/state checks. |
| deadflags-rmw | One read abort, ESR `0x92000007` | 4 | Same read-half behavior as rmw; retain exact flags/state checks. |

Only `split-store` actually violated the old host check. `_m3_signals` checks a
whole profile, so that one failure contaminated all eleven cell verdicts in
each of five profiles, producing the reported 55 FAILs. The pin's
`x86jit-core/src/usercopy.rs::probe_write` uses an arm64 `LDAXRB`/`STLXRB` pair;
`memory.rs::probe_write_mode` uses it for routed preflight. With PROT_NONE,
`LDAXRB` itself aborts. The guest store projection correctly retains W=1.
Neither K's saved trapframe/`mc_spare` transport nor the runtime's raw extractor
needs repair for this evidence.

The observer now permits this read syndrome only for the authored crossing
store with a translation fault and guest P=0. Permission/P=1 faults still
require a native write, as does the ordinary store. Exact FAR, raw EC, IL,
DFSC, FnV, S1PTW, CM, EA, reserved fields, signal policy, token ownership and
guest trap/error checks remain in force. All **55 exact cells now PASS in
offline replay**, including both x87 tokens in every profile. Mutation replay
rejects wrong access direction outside this preflight exception, wrong FAR
(including one byte within the same page and a tagged top byte), wrong EC,
permission DFSC substituted for translation, invalid FAR and wrong IL.

### Async region entry and the missing deferral proof

The first region interruption resumes at `m3_spin_e`, a valid authored loop
boundary, but its compiled region begins at `m3_async_spin`, before the six
loop labels. Its host PC belongs to the published range with that same entry.
The observer incorrectly passed the six resume boundaries as the set of
permitted region entries as well.

New commands also collect `m3_async_spin` with `nm` from the staged executable.
The observer keeps separate entry and resume sets: the function preheader is
an allowed entry only. Guest RIP must still match one of the six loop symbols;
host range, region-entry equality, optional codemap unit, owned return token
and delivered-state checks still apply. No runtime path is relabelled, and no
entry is learned from a handler or a compiled-unit report.

The original capture contains only six symbols and remains red for that entry
without additional artifact evidence. The regression separately reads the
saved authored ELF; if the linked file has been pruned, it reads the retained
fixture object and requires all six captured symbols to agree on one link
bias. Adding only that independently obtained symbol as metadata validates the
recorded region path. **All three async tiers remain NOT EXERCISED** in that
replay because their interruption records prove no compilation-critical-section
deferral. Neither symbol metadata nor a successful fixture supplies that proof.

### M3t-4 launch and binary diagnostics

`error-44.txt` records a UTF-8 decode failure after successful envelope decoding.
The sealed payload has fixture exit **2**, tracer exit **0**, no fixture stdout,
and no CONFIG/STATS. `jexec`'s shell fallback tried to interpret the authored
ELF after exec refusal and emitted binary instruction bytes into stderr. This
is an execution failure, not a corrupt PL011 envelope.

The standalone A1-derived command omitted setting
`debug.sce_xlate.translator`. XL commands set that path for their own legs and
restore the previous value; the kernel's initial translator path is empty.
The A2 setup did not establish one for this standalone leg. `fixture_command`
now explicitly sets `/root/orbis/orbis-xlate` before publishing the manifest
and launching the preflight. A fresh supervisor run must establish shared-child
execution; the old exit-2 capture cannot pass retroactively.

After seal/CRC validation, only the A1 diagnostic section accepts opaque bytes,
escaping invalid UTF-8 for inspection. Header, stdout hex, observer records and
end framing retain strict decoding. The private capture remains byte-identical.
The original replay now reports `exit=2, tracer=0` as a fixture FAIL; it cannot
skip CONFIG/STATS or turn a launch failure into PASS. Non-diagnostic byte
corruption, malformed evidence, named runtime failure and incomplete framing
still fail.

### Replay and validation

`test_int_xlate_replay` is enabled with `INT_XLATE_01_REPLAY` pointing to the
private run directory. It covers every exact cell/profile, every raw abort
token and mutation class, the artifact-bound async preheader and the remaining
deferral gap, and full sealed-console replay including the binary diagnostics.
It never changes archived captures or runtime/guest witness rows.

Unmodified full-console replay yields **250 PASS, 2 FAIL, 144 NOT EXERCISED**:
the real rfork launch failure and the async region's missing entry metadata
remain red. The separate artifact-assisted async replay removes that entry
error and retains only the missing deferral proof. These are host replay
results, not new HVF acceptance counts.

Python validation passed **514 distinct tests**, with **5 optional private
replays skipped** (519 cases). All four new integration replay tests were
enabled. Coverage includes the exact-state observer, M3 host recovery and
execution paths, A1/A2 runners, capture transport, M3t-1 witnesses/full gate,
M3t-2/M3t-3 observers, runner selection, signal framing/kernel host checks and
boot preflight. The final main run passed 465 tests with 4 skips; the signal
run passed 48 with 1 skip; the additional symbol-validation case passed in the
focused execution-path rerun. Use `PYTHONPATH=tests/orbis` and
`INT_XLATE_01_REPLAY` for the new private replay suite.

`cargo test --manifest-path runtime/orbis-xlate/Cargo.toml --workspace --offline
--locked` passed: **177 translator, 2 ABI, 1 C-header probe, 23 c1run and 9 c1gate
tests**. Both Python and Cargo used
`X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/34ceea8`; Cargo also used
`RUSTC_WRAPPER=` and `CARGO_BUILD_JOBS=4`. TMPDIR was
`.s32-int-tests-tmp` inside this worktree and was removed after validation.
`git diff --check` passed. No commit, standalone runtime/kernel/image build,
VM, x86jit edit, shared FreeBSD source/object write, other worktree edit or
architecture/ADR edit occurred. `bd prime` and `bd search` could not open the
shared Dolt LOCK (`operation not permitted`); no issue was created, changed or
closed.

## First M3t-2/M3t-3 arm64 run: separate results transport

2026-11-09, `spike/s32-arm64`, starting at `da633c63`; follow-up to
`op-xe1.26.10.2`. The supervisor ran
`A1_ACCEL=hvf python3 tests/orbis/run.py --arch arm64 --only m3t2 --only m3t3`.
The private `int-m3t-01.log` and `int-m3t-01/` job under
`/Volumes/Dane/orbkit-dev/private/s32/` record **8 PASS, 21 FAIL, 108 NOT EXERCISED**.
No new guest run was performed for this repair.

### Dedicated virtio results channel

Sharing PL011 permits kernel and syslog writes between arbitrary base64 bytes,
including in the middle of a line. The archive contains seven transport failures:
four invalid base64 frames, two unexpected-console-output failures, and one
incomplete/invalid envelope. The remaining failures include real observer gaps
and the three fixture exits below; removing transport corruption alone cannot
make this matrix green.

`tools/qemu/run.sh --arch arm64` now accepts `RESULTS` and optional
`RESULTS_CONTROL`, installs `virtio-serial-pci,id=resultbus`, and connects
`virtserialport,bus=resultbus.0,nr=1,chardev=results,name=org.openprospero.results`.
This is a non-console port. QEMU reserves port 0 for console compatibility
([upstream implementation](https://github.com/qemu/qemu/blob/master/hw/char/virtio-serial-bus.c));
port 1 avoids firmware/system-console selection. FreeBSD's existing
`sys/dev/virtio/console/virtio_console.c` creates `ttyV<unit>.<port>` and
registers `virtio_pci/virtio_console`; `OPENPROSPERO_ARM64` now includes that
driver. No shared FreeBSD source was edited. Device naming/attachment remains
to be confirmed on the next supervisor boot.

The A2 environment binds `RESULTS` to its private `results.log` and discards
inherited results/control settings. Guest setup verifies the character device,
opens it once on fd 3, configures raw/no-echo/no-flow-control output while that
fd remains open, then writes frames and the job-completion marker through fd 3.
All setup diagnostics and kernel/syslog lines retain `/dev/console`. The host
drains PL011 into `console.log` for the entire VM lifetime and reads frames only
from the independent results file after QEMU exits. Missing results cannot fall
back to console bytes. Console panic/job-failure checks remain independent of
the result stream. The amd64 COM2 argv and `/dev/cuau1` path are unchanged.

The gzip/base64 decoder is unchanged: one envelope/member, canonical base64,
CRC/length, complete end seal, no trailing data or raw fallback. Live arm64
frames now go directly to this strict decoder, including rejection of syslog
outside the envelope. `legacy_console=True` is an explicit offline-only replay
option for earlier captures; the live entry point never enables it.

### The three status-256 fixture exits

Each saved `M3T3-END` has guest wait status 256 (exit 1), with successful tracer
and cleanup. Decoding its stdout hex identifies the failed authored predicate:

| Step / private capture | Executed leg | Authored failure and repair |
|---|---|---|
| 52 / `capture-52.txt` | `xlate_fork_resources`, interpreter, default args | `setup fail` before the first `resources begin`. This is initialization, before fork/COW assertions. That preamble performs shared/private anonymous mappings, pipe creation and a two-byte write. The old generic marker cannot identify which individual setup call failed. The anonymous-placement bug below is real and repaired; a fresh run must confirm this leg. |
| 67 / `capture-67.txt` | `xlate_fork_resources`, block, `refusals` | `shared-vm-refused begin` then `shared-vm-refused fail`. Three observed spawn events and three shared-child runtime stages prove the fixture incorrectly expected ENOSYS for valid RFMEM forms already implemented by M3t-4. The legacy cell/argument now checks only deferred vfork ENOSYS/no child. Positive RFMEM proof remains in `xlate_rfork_mem`; the verdict is not weakened to accept unexpected children. |
| 95 / `capture-95.txt` | `xlate_fork_exec`, block, `unselected` | `exec-unselected begin` then `setup fail`, with no old-continuation marker. The first operation after begin is `ff_map(0)`; this is the private anonymous-map setup assertion, before exec is attempted. It is not an unselected-exec policy failure. |

The arm64 mmap adapter previously undid a native placement above the guest
ceiling but retried only nonzero hints, setting the retry hint to zero. Native
`vm_map_find_min` can choose the translator's high native data/anonymous cluster
for a zero hint too. Thus the fixtures' ordinary `mmap(NULL, ...)` could return
ENOMEM despite free guest space. This source-level cause is consistent with the
two setup failures; the archive has no syscall errno/address witness that could
prove every intermediate allocation retrospectively.

The retry now also handles hint zero. For anonymous/guard nonfixed mappings it
uses FreeBSD's aligned hole search with the guest ceiling, under the map's write
lock (the search splays the tree), then `kern_mmap` with `MAP_FIXED|MAP_EXCL`.
FreeBSD reports an exclusive-placement collision as ENOMEM. A retry requires
an observed overlapping mapping; otherwise that native error propagates.
A confirmed race advances to another aligned hole and cannot replace a competing
mapping. Native accounting, shared/private inheritance, requested alignment,
MAP_32BIT and guard semantics remain with FreeBSD. Failed placement, rollback,
and native errors cannot commit adapter metadata or flexible-memory charge.
Fixed and device mappings retain their original refusal/no-retry path. New
fixture diagnostics distinguish failed shared/private mmap setup without
printing addresses or payloads.

### Two interruption-witness cells

The exact cells are **`m3t2/xlate_suspend_wait/block`** and
**`m3t2/xlate_suspend_wait/region`** (`capture-12.txt` and `capture-13.txt`).
Both return `NOT EXERCISED: no owned interruption execution witness for suspend
request` from the independent observer. This is the same evidence class on
amd64: blocked GUEST-entry masked-read/sigsuspend-mask does not supply an
Interrupted execution boundary, as recorded in
[the M3t-2 evidence gaps](s32-m3t2-live-run.md#remaining-not-exercised--acceptance-dependencies).
A selected compiled profile, successful syscall or fixture stdout cannot prove
compiled execution. The A2 summary now preserves the observer's explicit
NOT EXERCISED classification (including its separate compile-deferral gap).
Malformed evidence and other semantic failures remain FAIL. No missing witness
is invented and no amd64 verdict is relabelled as a measured PASS.

### Host validation

Host tests exercise QEMU argv through a mocked executable (file/socket backends,
explicit non-console port, bad paths, missing RESULTS, and unchanged amd64 argv
against `da633c63`), guest channel setup, separate console/result reading with
more than a pipe of console output, missing-result refusal, console panic,
duplicate/truncated frames and rejection of interleaved chatter. Existing
decoder CRC/base64/truncation tests remain in force. Mmap tests execute the
production adapter against VM doubles and include zero-hint shared/private
and guard placement, requested alignment, ceiling exhaustion, rollback/error
accounting, native ENOMEM without collision, and a placement race that preserves
the competing mapping.

`INT_M3T_01_REPLAY` enables three host regressions against the private job:
unchanged stdout/status of all three failed fixtures, the three obsolete
refusal-leg child creations, and the two unavailable interruption witnesses.
The tests read the archive without copying private evidence into Git or
rewriting any saved capture.

Validation passed **575 distinct Python tests**, with **8 optional private
replays skipped** (583 cases). The main run completed 534 cases (526 passed,
8 skipped); the follow-up passed 136, with 87 cases shared between the runs. The new
`INT_M3T_01_REPLAY` regressions were enabled. The follow-up includes actual
FreeBSD-header syntax checks of the kernel adapters for arm64 and amd64, using
the shared FreeBSD tree read-only; these caught and resolved the missing
`vm_extern.h` declaration before handoff. Coverage spans A2, capture transport,
M3t-2/M3t-3 fixtures/observers/gate, runner/selection, XI/dmem/mmap adapters,
xlate traces, A1/preflight, and mocked QEMU channel selection. Final mapping
tests assert the write-lock requirement and FreeBSD's ENOMEM collision behavior.

`cargo test --manifest-path runtime/orbis-xlate/Cargo.toml --workspace --offline
--locked` passed **216 tests**: 181 translator, 2 ABI, 1 C-header probe, 23 c1run
and 9 c1gate. Python and Cargo used
`X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/4995c39`; Cargo also used
`RUSTC_WRAPPER=` and `CARGO_BUILD_JOBS=4`. `TMPDIR` and `CARGO_TARGET_DIR` were
inside `.s32-m3t-tests-tmp` in this worktree; that directory was removed after
validation. Shell syntax and `git diff --check` passed.

No commit, standalone build, VM, x86jit edit, shared FreeBSD source/object write,
other worktree edit, or architecture/ADR edit occurred. The supervisor still
needs a fresh HVF run to measure attachment, clean results and the repaired
fixture legs; old corrupted captures and missing evidence remain unaccepted.
`bd prime` and `bd update op-xe1.26.10.2 --claim` could not open the shared Dolt
LOCK (`openat LOCK: operation not permitted`), and the claim also reported the
shared `.beads.gate.lock` outside the writable sandbox. No bead was changed,
closed or synced.

## M3t-2/M3t-3 Simplify fixes (2026-11-09)

Host implementation on `spike/s32-a2-m3tfix`, starting at `24fb0a5f`, following
the owner's 2026-11-08 Simplify decision and the private `int-m3t-02` diagnosis.
Required core tiers are native, interpreter and block. M3t-2 now returns a
structured core result: validated evidence earns PASS independently of the
full original suite. Both A2 execution/native replay and the amd64 runner use
that result. Full original-suite acceptance has a separate NOT EXERCISED row.
Non-core region/chain/helper/compile-deferral legs remain named accepted gaps;
saved A2 plans obey the same policy. M3t-3's existing non-core selection and
missing-execution gaps also report NOT EXERCISED. Strict request, snapshot,
continuation and execution validators remain available and unchanged.

The M3t-2 generator now bounds marker reads to the write extent, following
M3t-3's existing matching pattern. `sf_event` deliberately writes no NUL. A host
regression executes its actual marker construction with poisoned trailing
bytes, switches from sigsuspend-mask to active-handler, and checks the next
request's cell. Both generated observer files were regenerated from source.

The peers secondary caller now has 30000 one-ms polling ticks: the nested
`ff_wait` permits 5000, leaving 25000 for fork/rebuild and cold compilation
under the 100-ms hold. The observer's independent leg watchdog remains in
force. Secondary await and join timeout failures have distinct diagnostics
and exit codes 95 and 96. A host test runs the production polling/join code
with delayed completion, then independently forces each timeout.

M3t-3 producer `m3t3-sdt-v2` retains terminal REPORT kind and all three scalar
arguments privately. EXIT, PANIC, INIT and failed SELFTEST have separate named
public diagnostics; RIPs, arbitrary details and panic source lines stay private.
Fixture stdout and stop records are decoded before a nonzero guest wait status
is reported. Legacy v1 captures remain readable with their original lossy stop
schema. The two resources default failures in `int-m3t-02` have exit 70 before
any fixture marker; the interpreter exec-unselected failure has exit 70 after
fixture entry. All three retain a zero legacy reason, so their exact EXIT versus
PANIC cause cannot be recovered. The old active-handler capture remains FAIL;
changing the observer source cannot repair recorded request attribution.

Source audit of `runtime/orbis-xlate` found no named `EX_SOFTWARE` path, but
several explicit native exit-70 paths. Before the first fixture marker these
can include startup registration/start/map/band/span failure (`lib.rs`), Rust
panic (`lib.rs`), the optional native selftest (`sys.rs`), early dispatcher
stops such as unsupported instructions, unmapped accesses or protocol/exception
failures (`lib.rs`/`run.rs`), and host signal transport failure (`host_signal.c`).
Later paths include thread preparation/publication/join/detach, lifecycle
shutdown/parent/child rebuild (`threads.rs`/`run.rs`) and shared-child refusal
(`shared_child.rs`). Some transport/publication paths exit without an EXIT or
PANIC report, so absent terminal reports cannot establish a specific cause.
Fixture support uses exit 1 for generic setup/assertion errors; the explicit
child-rebuild-failure fixture expects a runtime-generated child exit 70 and
uses 93 if that injection fails to occur. It does not synthesize exit 70.

Validation covered 518 distinct Python tests across the main and follow-up
runs: 513 passed and five optional/LLVM-dependent checks were skipped. The main
512-case run exposed two subcase errors in one transport test's obsolete tuple
mock; that test and its gap expectations were updated. The final 113-case run
passed with four optional private tests skipped, including all six explicitly
enabled `int-m3t-01`/`int-m3t-02` replay checks. The new producer/decoder and
fixture regressions passed in the broader run. Both raw/public C syntax checks,
shell syntax and `git diff --check` passed. Tests used the requested
`X86JIT_DIR=$HOME/src/unemu-org/x86jit-pins/4995c39` and a `TMPDIR` inside this
worktree; the scratch directory was removed afterwards.

No runtime code changed; Cargo tests were therefore unnecessary. No standalone
build, VM, commit, push, pin/x86jit edit, shared FreeBSD source/object access,
other worktree edit, architecture/ADR edit or retail-kernel access occurred.
Beads claim `bd update op-xe1.26.10.2 --claim` remained unavailable because the
shared workspace gate and Dolt LOCK are outside the writable sandbox; no bead
was changed, closed or synced.

## Stored final amd64 gate oracle (2026-11-09, op-xe1.26.23)

Work on `spike/s32-a2-oracle` at `dce086a6` inspected the final Mac TCG gate
read-only. The original generic archive error concealed two sequential faults:

1. `native_capture()` parsed the complete XL capture successfully, then copied
   metadata only from before `XL-TRACE-BEGIN`. Production prints
   `xl-cleanup-rc=0` after `XL-TRACE-END`. Parsing the selected native capture
   therefore raised **`ValueError: missing cleanup status`**. The synthetic
   captures used by earlier tests put cleanup before the trace and missed this.
2. After preserving that trailer, recording reached the XL lazy modes and
   raised **`FileNotFoundError`** for `extra/root/orbis/xlate_lk_lazy_observe`.
   Observe, forged and real are command labels sharing the authored executable
   `xlate_lk_lazy`; those three label-named files should not exist. Recording
   and replay now resolve the executable through `xlate_trace.SONY_COMMANDS`,
   just as the guest runner does. Each label still records its executable hash.

This was not a separate `check.sh` layout, stale pin, or missing native trace.
There are **414 complete result frames**: 320 other gate steps, 33 XL captures,
35 M3t-2 captures and 26 M3t-3 captures. The staged amd64 translator exists.
All 15 native observer captures pass their existing verdict and match their
staged executable hashes. The preserved M3t-3 fixture inventory, fixture-manifest
hash, runtime/library identities and observer-plumbing hashes match. The pin
hash also matches this worktree; historical source and observer bundle hashes
differ from today's checkout, as expected. The old recorder did not call
`validate_binding()`; its first rejection was the lost cleanup marker.

The recorder now checks any preserved `m3t3-evidence.json` against the preserved
payload inventory, staged fixture manifest, executables, runtime/library,
observer plumbing and private public delta. Each native M3t-3 header must match
that historical source/pin/fixture/observer/public-plan binding and runtime.
It does not require historical sources to equal today's sources: the current
source check belongs to preparation of a new VM. Missing or altered bound
files still reject recording. `profile.json`, `checks.txt`, `xlate-checks.log`
and nested `runs/` are not required archive inputs; the top-level frames carry
the evidence. No subrun is spliced into another capture.

Native stdout bytes, status, PID/TID identities, symbols, RSS records and trace
rows remain selected from the original XL text. Cleanup metadata can occur on
either side of the trace. Duplicate/missing/nonzero cleanup, DTrace loss,
malformed native records and incomplete calibration pairs remain errors.
Translated semantic failures do not discard intact native pairs. Packed frames
still use the strict envelope/CRC decoder. Frame discovery now scans the log
once and also rejects nesting and unmatched ends; the former implementation
rescanned the 83-MiB gate log for each frame. A shared raw native capture is
encoded once and retained under each image key.

The validated candidate has **90 capture entries / 89 image hashes**:

| Family | Entries | Coverage |
|---|---:|---|
| XL | 75 | Raw calibration pairs, firmware-dependent command labels and M3t-1 raw/public native pairs |
| M3t-2 | 9 | Four raw fixtures, four public fixtures and `thread_suspend` |
| M3t-3 | 6 | Exact, resources/default, resources/busy, peers, signals and exec/default |

Schema remains `orbis-native-oracle-1`: it already supports observer leg keys,
argument identities, per-image hashes, accelerator and source revision. No new
wire fields or reinterpretation of recorded bytes is needed. Loading either
JSON or an in-memory candidate uses the same `Oracle` validator. A changed
fixture hash yields NOT EXERCISED on lookup, independently for each image.

### Private output and saved arm64 replay

The exact archive command above reached exclusive creation of
`/Volumes/Dane/orbkit-dev/private/s32/a2-native-gate-09c917fd.json` under
`umask 077`, then failed with **`PermissionError: [Errno 1] Operation not
permitted`**. This session's writable roots include the worktree and temporary
directories, not the private volume. The archive was **not created**. No copy
was placed in Git or another persistent location. The remaining supervisor
step is that same archive command from a session allowed to write the private
store; no VM or build is required.

`arm64_groups.py` exposes offline evaluation through `evaluate()` rather than
a replay CLI switch. The worker recorded and validated the complete candidate
in memory, then evaluated the saved `int-all-02` plan, nonce, sealed results
and console with that candidate. Diagnostics used a mode-0700 temporary
directory under `/private/tmp`, removed afterwards. The saved run was not
modified. This was **candidate replay**, not a claimed replay from a saved JSON.

The saved arm64 run no longer contains `extra/root/orbis` (or its packed image).
It retains fixture object files, which cannot substitute for staged executable
hashes. Replay preserves the artifact guard and returns exit **5**, with
**272 PASS / 0 FAIL / 262 NOT EXERCISED**, unchanged from its saved verdict.
Of the native-related rows:

| Family | PASS | FAIL | NOT EXERCISED |
|---|---:|---:|---:|
| XL calibration/comparison/selftest | 0 | 0 | 81 |
| M3t-1 native comparison | 0 | 0 | 9 |
| M3t-2 native | 0 | 0 | 9 |
| M3t-3 native | 0 | 0 | 12 |
| Total | **0** | **0** | **111** |

**105** rows find a stored candidate entry but cannot bind an unstaged authored
executable. The remaining **six** M3t-3 rows retain their explicit deferred
scope reason. No native row becomes PASS or FAIL. Independent diagnostic
comparison of saved observer identities shows the four raw M3t-2 executable
hashes match the candidate. All eight authored M3t-3 destination hashes in the
saved arm64 plan differ, so restoring those exact arm64 artifacts would still
leave the six covered native M3t-3 legs NOT EXERCISED for SHA256 mismatch.
XL has no in-capture executable digest, so its deleted binaries cannot be
replaced with a source-hash guess. These diagnostic identities were not used
to bypass the runner's staged-executable check.

### Validation and handoff

Synthetic host regressions cover production trailer placement, lossless shared
raw capture selection, lazy-label executable binding, changed/missing artifacts,
amd64 runtime admission, mixed packed/typed framing, malformed/duplicate frames,
historical manifest corruption, M3t-2 and M3t-3 native replay, distinct argument
legs and preservation of native evidence when a translated semantic check fails.
Test scratch space is uniquely named inside this worktree and removed afterward.
Final validation ran `test_oracle_trace` and `test_arm64_groups`: **46 passed,
four skipped (50 cases)**. Three skips require unrelated optional private runs;
the fourth is the existing compiler-invoking reaper test, excluded by the
owner's no-builds instruction. All 10 new synthetic archive tests passed.
`git diff --check` passed, and no test scratch directory remains.

No commit, build, VM, other-worktree edit, shared object/source write, x86jit or
pin edit, architecture/ADR edit, or retail-kernel access occurred. `bd prime`,
`bd show op-xe1.26.23` and `bd update op-xe1.26.23 --claim` were attempted;
the shared workspace gate and Dolt LOCK were denied by the sandbox. No bead
was changed, closed or synced.

## int-all-04 field audit and A2 fix worktree (2026-11-09)

This audit starts at integration `8bbe89c8`, branch
`spike/s32-a2-m3tfix`. The supplied run has 348 PASS / 18 FAIL. The fixes
below have **host validation only**. Exact guest parity is **not yet achieved**;
in particular, this is not a claim that the next HVF run passes all 18 checks.
No kernel or VM-image build or VM was used for diagnosis. The archive and captures
are read-only inputs; no retail kernel was read. Beads creation failed at the
shared workspace gate and Dolt `LOCK` with `operation not permitted`; no bead
was closed, no commit or push was made.

The audit reads the readable private `a2-native-gate-09c917fd.json`, not an
assumed original run directory. `tests/orbis/a2_guest_diff.py` uses the existing
XL parser, M3t-1 state decoder/comparator identity rules, and M3t-2 capture
parser. It emits every differing stdout field, aligned syscall/signal field,
and handler/context/resume state word for **all** translated tiers. Auxv is
matched by type, so one absent pair does not mislabel all following pairs.
The output contains private authored-capture values and belongs outside Git:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 tests/orbis/a2_guest_diff.py \
  --run /Volumes/Dane/orbkit-dev/private/s32/int-all-04 \
  --oracle /Volumes/Dane/orbkit-dev/private/s32/a2-native-gate-09c917fd.json \
  > /private/path/a2-field-differences.json
```

The tool is diagnostic only. It does not rewrite a capture, run a guest, bind a
new executable to an old hash, or substitute for a verdict.

### The 18 failed checks

Offsets below are translated minus native. All addresses in the evidence are
from authored fixtures or public FreeBSD launchers; none is a retail kernel
address. The table gives the union across tiers, rather than just the first
reported cell. `argN` denotes a syscall argument, not a saved register.

| Failed check | Exact differing fields | Cause and disposition |
| --- | --- | --- |
| `xlate_regs` | RSP in all eleven records: +128; entry RDI: +136; mmap result RAX, subsequent munmap RDI, corresponding syscall retval[0]/arg0 | Different exec inputs plus host page-size-array length; different unhinted mmap placement. The stack writer is repaired for identical inputs. Historical launch/mmap differences remain strict. |
| `xlate_sig` | Initial handlers for signals 1, 18, 21, 22; flags for 14, 24, 29; all four catch-mask words for 14 and 24 | Inherited launcher signal state differs. The old mask, disabled altstack, subsequently installed/queried actions and final blocked mask agree. This is not a signal-frame serializer difference. No kernel reset or comparison exemption is introduced. |
| `xlate_auxv` | `AT_PAGESIZES` -8, `AT_PAGESIZESLEN` 32 versus 24, `AT_ENVC` 13 versus 16, `AT_ARGV`/`AT_ENVV` +136; missing `AT_TIMEKEEP` and `AT_FXRNG`; pair order; write buffer pointers, aux write length/return values -32 | ARM `MAXPAGESIZES=4` versus amd64 3, unequal environment, and deliberately removed native ARM VDSO capabilities. The array allocation is fixed. Missing guest VDSO capabilities and input mismatch remain open. |
| `xlate_fault_rd` | Observed trapsignal trapno only: ARM data-abort EC versus amd64 page-fault number | Raw **host** observer record with guest delivery closed. Narrow named comparison rule below. |
| `xlate_fault_wr` | Same trapno-only difference | Same rule. |
| `xlate_fault_ro` | Same trapno-only difference; signo, code and address agree | Same rule. |
| `xlate_fault_none` | Trapno plus mmap retval[0] and fault address | The raw host class is handled narrowly; the guest-visible mmap/address difference remains a failure. |
| `xlate_fault_high` | Same trapno-only difference | Same rule. |
| `xlate_code_signal/native-comparison` | RSP/RBP/R14 +128; R12 is the returned code mapping; corresponding stack-pointer args and mmap/mprotect addresses | Stack/input and mmap causes, not FP/selector corruption. Self-TID RDI also differs in raw state and is already validated/normalized by existing self-signal provenance. |
| `xlate_exact_fault/native-comparison` | RSP +128; RSI/RDI, fault RIP, `addr` and `si-addr` follow three differing mmap results; saved RFLAGS differs by RF; corresponding syscall mapping/pointer fields | Stack/input, mmap placement, saved fault RF. RF is fixed on arm64. Guest signo/code/trapno/error bits agree. Raw host recovery signal records are additionally present and already independently accounted for by M3t-1. |
| `xlate_sig_async/native-comparison` | RSP +128; raw RBP +128; some raw RIP samples differ by 27 and native saved RF is set | Stack/input and saved RF differ. Existing async comparison groups samples by authored instruction boundary and defined registers. A2 now compares all saved RFLAGS bits as well; no async RF exemption is added. |
| `xlate_sig_edit/native-comparison` | RSP/RBP +144; RSI +256 after alignment of the fixture's stack allocation; saved RF; stack syscall args +144 or +128 after signal-frame alignment | Unequal input lengths, signal-frame rounding, and missing saved fault RF. The writer and synchronous RF are fixed; input mismatch remains. |
| `xlate_sig_nested/native-comparison` | Main-stack RSP/RBP/RSI/RDX +128; nested pre-handler RIP is 736 lower; synchronous saved RF | Stack/input; guest trampoline was at shared-page offset zero instead of the pinned public amd64 entry offset; missing fault RF. Trampoline and synchronous RF repaired. Raw self-TID differences have the existing same-run normalization. |
| `xlate_sig_shadow/native-comparison` | RSP/RBP +128 and stack syscall arguments; raw self-TID RDI | Stack/input mismatch. All authored markers and queried-action selfchecks pass. No evidence of a guest action-shadow implementation bug. |
| `xlate_sig_shadow_reset/native-comparison` | RSP/RBP +144; main-stack arguments +144 and handler-stack arguments +192 after 64-byte frame alignment; raw self-TID RDI | Stack/input and existing frame alignment. Reset-to-default/fatal status agree. |
| `xlate_sig_wait/native-comparison` | RSP/RBP/RSI/R14 +144; stack syscall arguments +144 or +128 after frame alignment | Stack/input mismatch. Successful 417's native `EJUSTRETURN` versus XI zero is already normalized only after independently checking the restored context/resume image. Native nonlast 431 versus XI terminal return also already has its reviewed normalization. |
| `signal_frame/native-comparison` | RSP/RBP +144; synchronous saved RF; stack syscall arguments +144 or +128; raw self-TID RDI | Stack/input plus missing fault RF. All nine stdout markers and invalid-417 selfchecks agree. |
| `m3t2/xlate_suspend_rep/block` | Exactly one successful freeze has one successful 634 copy/return, with RCX zero at the completed-copy boundary; the other 30 have three copies each | Fixture retry-path bug, made scheduling-dependent by where suspension lands. Fixed without weakening the observer. |

The raw M3t-1 syscall dump also shows native successful 417's `errno=-2` versus
XI zero, creation timestamps and terminal nonlast-thread exit returns. These
are not new ABI defects: the existing guest projection, creation provenance and
nonlast-exit comparison already handle them. The diagnostic intentionally keeps
raw evidence as well as decoded states. Across these captures, defined FP/XSAVE/YMM
fields, selectors, FS/GS bases, guest signal masks, alternate-stack descriptors,
and saved guest fault trap/error fields have no additional differing fields.

### Exec-stack root cause and repair

Public FreeBSD `exec_copyout_strings` allocates `MAXPAGESIZES * sizeof(long)`
below the 64-byte canary. The amd64 value is 3; ARM's is 4. Rewriting the array's
contents later in `orbis_copyout_auxargs` did not repair its length, its address,
or all addresses below it. `orbis_arm64_copyout_strings` now uses the same
public native algorithm with three guest slots and a 64-byte canary. The
execpath, canary, pagesizes, argument/environment strings, fixed `AT_COUNT`
reservation, argv/envp vectors and ps_strings use native amd64 order/alignment.
Only the ARM sysvec installs this writer. The amd64 hook remains unchanged.

This does **not** explain the entire measured +128 offset by itself. The saved
native auxv proves 16 environment entries, while arm64 has 13. From pagesizes
and argv[0] addresses, the rounded native argument/environment string region is
328 bytes, versus 208 on arm64. Three extra env pointers contribute another
24 bytes. The extra ARM page-size slot subtracts 8 bytes, leaving a +136
argument-block difference and a +128 aligned RSP difference. After correcting
the array allocation, those historical unequal inputs still cannot produce
identical stacks. Inventing three environment strings or padding the stack to
one particular capture would break exec's contract. The archive does not
contain the missing environment strings, so their original contents/order
cannot be reconstructed from these records.

Likewise, the initial `xlate_sig` differences precede guest mutations. Native
launch comes through the interactive gate shell; A2 comes through rc.local and
bounded noninteractive shells. FreeBSD `execsigs` intentionally retains ignored
dispositions and some action bookkeeping. Resetting them in the ARM kernel
would break inherited signal semantics. A future native/translated measurement
must supply the same environment **and** initial signal context, recording
those inputs explicitly; an executable hash alone does not bind exec inputs.

### Signals and the one new comparison rule

The ARM guest trampoline is moved to `XI_X86_SIGCODE_OFFSET`, the entry offset
in S32's pinned **public FreeBSD amd64** VDSO. Both the guest-page copyout and
saved guest RIP use that constant. Its own x86 instruction sequence follows the
public trampoline, including the full-width RAX setup and fatal fallback.
No ARM instruction bytes or native host PC is exposed as guest signal code.

ARM signal frames now set the x86 saved RF bit for synchronous faults. Debug,
breakpoint and overflow traps preserve their existing flags. The handler
continuation retains RF too: another admission can precede the trampoline's
first instruction, so clearing it in the frame builder would be premature.
The native amd64 builder is unchanged. Per-instruction RF retirement in the
engine and async RF in the TCG archive remain open; this repair does not
establish their all-bit equivalence.

`ARM64_CONTAINMENT_HOST_TRAP` applies only to the five named raw memory-fault
fixtures, arm64 `xlate` mode, with guest delivery closed. `_fixture_evidence`
first checks the original complete ARM signal tuple, including EC, address,
signal/code, fixture syscall sequence and output. The differential then projects
**only** that host observer trap class from ARM EC to amd64 page-fault class.
It refuses an added XI guest trap. A wrong signo, code, EC, address, status or
mmap result still fails. This is permissible because this FBT record is a host
abort which cannot be delivered through an Orbis handler in this mode. The
rule never changes guest siginfo, a signal frame, ESR/FAR recovery validation,
or any M3t-1 record. Mutation tests cover each excluded/retained field.

Host replay of the **unchanged** private captures now passes `fault_rd`,
`fault_wr`, `fault_ro`, `fault_high`; `fault_none` still fails on placement.
These are comparator re-evaluations, not new target executions. There is no
broad stack, pointer, auxv, sigaction, RF, errno, or mapped-address exemption.
A2 M3t-1 now compares every saved RFLAGS bit, rather than allowing RF to
disappear under the historical arithmetic-condition flag mask. Both replayed
native legs and translated legs use that stricter mask; the amd64 gate keeps
its existing flag contract. A mutation test proves an RF-only difference is
retained in A2 state signatures.

### Guest-visible work still open

The ARM sysvec intentionally clears `SV_TIMEKEEP`, `SV_RNG_SEED_VER` and
`SV_DSO_SIG` so the native ELF writer cannot advertise ARM timehands or ARM code
to x86 guests. Consequently `AT_TIMEKEEP` and `AT_FXRNG` are absent. They are
readable by the guest; the audit does **not** waive this difference as a host
property. A correct replacement needs guest-compatible readable capabilities,
including live RNG-generation semantics and a correct timecounter/fallback
policy. Merely inserting the native oracle's pointer values, pointing at ARM
structures, or freezing a copied RNG-generation counter would be incorrect.
This patch does not fabricate those entries, so full auxv parity remains open.

Unhinted mmap placement also remains visible and strict. Public
`kern_mmap`/`vm_map_find` depend on `vm_daddr`, the inherited `RLIMIT_DATA`, and
anonymous clustering. The public defaults are 32 GiB on amd64 and 1 GiB on
arm64. `imgact_sce` does not initialize text/data VM metadata; FreeBSD's
same-map exec-reuse path can retain the native launcher's values. A2's guest
window retry adds another placement path. In the capture, hints for the three
exact-fault mappings and the coherence mapping are raised past the amd64 heap
but honored on ARM. A fix cannot hardcode the native launcher's observed data
base. This needs a defined guest placement/limit policy and a matched-input
measurement without changing existing amd64 behavior; it is not solved by the
stack writer. No mapped pointer is normalized away here.

### REP classification and host validation

The independent M3t-2 observer requires at least two successful 634 copies for
every ready request. `run_rep` previously issued the second/third read only
inside `if (partial)`. A completely valid suspension between copies took the
retry branch with one read, then resumed normally. `int-all-04` block has
exactly that shape: 30 valid partial samples plus one successful completed-copy
sample with RCX zero and one read. Interpreter has only the 30 partial samples.
This is a **fixture protocol bug with scheduling-dependent triggering**, not a
translator defect established by this run, and not an accepted flake. Every
successful freeze now takes its repeated read before classifying partial REP;
partial samples retain the post-delay third read. Changed snapshots still fail.
Changing this authored executable requires a newly matching native archive
entry; the old artifact hash is not bypassed.

`test_orbis_exec.py` executes the production ARM writer against the actual public
FreeBSD amd64 copyout routine with identical synthetic inputs: 6,528 combinations
of argc, envc, string lengths, execpath and auxargs presence; byte-for-byte stack
comparison, pointer/length comparison, and failure injection at every copyout.
The aux writer is a pointer/length serialization double: this proves stack
allocation parity, not the still-open VDSO auxv contents. Signal host coverage
runs the same production frame/queue builder under amd64 and ARM policies,
including nesting, fault RF, traps, async input flags and failed publication.
The REP host test executes the real production retry loop, forces one non-REP
freeze followed by 30 partial freezes, and rejects a changed repeated snapshot.
The optional private diagnostic test covers every failed image and confirms
the measured REP read census without changing evidence.

Validation after the repair: the selected xlate/M3 integrity/A1/A2 Python run
contains 170 tests (three optional private-evidence tests skipped); its missing
VM-header failure was repaired and the affected amd64/arm64 syntax gate rerun
successfully. Eight signal adapter tests pass (the separate guest-build method
is excluded from the final host-only run), 44 suspend observer tests pass, and
all eight new diagnostic/exec/REP tests pass with private replay enabled.
The 29 additional M3t-1 gate/witness/replay tests pass with five optional
private-input tests skipped; the M3 integrity suite also passes after the
stricter A2 RFLAGS comparison. Native calibration still passes in all nine
private M3t-1 replays; their guest comparison failures remain visible.
`cargo test --offline --locked --workspace` passes 220 unit/doc tests using
`X86JIT_DIR=~/src/unemu-org/x86jit-pins/4995c39`, a private Cargo target directory,
and TMPDIR inside this worktree. The pinned x86jit emits existing declaration
warnings; no x86jit source was changed. All scratch files are removed at handoff.

The supervisor advanced HEAD externally during the audit, first to `d444c99e`
then `99958f0e`, and later `f5d6fe98` for S24 changes. Those commits were left intact;
the A2 changes reported here remain uncommitted. There was no reset, merge,
commit or push by this worker.

## A2 launch, shared data, placement and RF continuation (2026-11-09)

This continuation starts at `bb67be08` in the owner's
`spike/s32-a2-m3tfix` worktree. Changes have **host validation only**.
The historical oracle does not record the complete native launch context, so
exact reproduction of every historical input and address is **not established**.
No native capture, executable hash or guest pointer is rewritten to hide that.

### Launch path derived from public guest code

`run.py:Run.start_session` runs the test shell through getty/login, the root
login shell, then `PATH=/tmp/f3-session:$PATH script ... -sh`. Public FreeBSD
`init.c:start_getty` passes only `TERM=vt100` for the amd64 serial console.
`getty/main.c` installs the CPU-limit signal handler and enters `login -p`;
`login.c` applies the root login class, environment and signal actions; the two
interactive shells run the installed profiles. In particular, the login path's
catch masks/flags survive an exec even when a caught handler becomes default.
This explains why merely setting ignored signals in the ARM kernel would not
repair the measured queries.

A2 now uses that same getty/login and two-shell path on a private pty. The outer
`script` supplies getty's controlling terminal; `env -i TERM=vt100` immediately
before getty discards its extra `SCRIPT` variable. The inner `script` still owns
the results port, while fixtures receive its child pty and their existing
per-leg stdout/stderr redirections. The controller's results/fifo descriptors
are closed before its child session starts. Both actual shell prompts are
observed before sending commands; the inner transcript flushes immediately.
Its transcript filename temporarily changes `SCRIPT`, which is restored to
`/dev/null` in its existing environment slot before any payload. No profile
file is modified and no A2 variable is exported into a fixture.

The guest sets the public amd64 `MAXDSIZ` ceiling (32 GiB) before login applies
its resource class. This removes the ARM 1 GiB clamp; the same root login class
supplies the other limits and umask. Orbis's existing stack-limit clamp still
supplies its guest limit. Argv, working directory, proccontrol/jexec invocation,
fixture timeout and observer scripts remain the shared amd64 command producers.
Raw XL/M3t-1 spooling now runs as a shell group, without the compressed transport
helper's 077 umask, HUP/INT/TERM traps or extra exec shell. M3t-2/3 keep the same
compressed helper as their amd64 legs. Failed payloads still produce sealed
captures. This is a source-derived launch path, not a list of three invented
environment strings to force `AT_ENVC` to 16.

`A2-SESSION-BEGIN/END` in private `results.log` retain the ordered, NUL-separated
environment bytes, umask and native shell limits before the first leg.
`a2_guest_diff.py` decodes those fields without inferring a missing historical
native environment. The native archive has no matching input record. A fresh
measurement must check the environment count/bytes and the initial sigaction
queries; host shell tests cannot prove the installed FreeBSD login session's
runtime state. The recorder is session-level; per-leg changes made by the shared
drivers (including the M3t-2/3 077 umask) remain part of their command contract.

### Shared-page capabilities and a narrow comparison policy

ARM retains `SV_TIMEKEEP` and the native `SV_RNG_SEED_VER` capability. The ELF
writer therefore emits both entries in the normal amd64 order, without adding
or removing aux pairs afterward. ARM HWCAP and native ARM VDSO code entrypoints
remain unadvertised.

`AT_TIMEKEEP` points at an immutable, disabled **amd64-layout** timekeep record
in the guest signal page. Its version is 1 and `tk_enabled` is zero. The public
FreeBSD amd64 VDSO reader returns `ENOSYS` before reading a timehand/counter;
its caller can use the clock syscall. This is an explicit fast-clock capability
difference, not a live timekeep implementation. The ARM runtime currently
implements guest RDTSC with `CNTVCT_EL0`. Native ARM timehands may select the
physical counter and their MD field is `th_physical`, where x86 expects
`th_x86_shift`. Native ARM timehands cannot simply be relabeled as x86 TSC,
HPET, Hyper-V or PV-clock timehands. A compatible active clock needs an explicit
counter-domain contract and publication mechanism; no frozen enabled timehand
or guessed scaling is exposed here. The disabled record needs no periodic
update and no shared-page allocator lifetime across module reloads.

`AT_FXRNG` points into a read-only, non-executable alias of the **same native
FreeBSD shared-page object**. Its version/generation structure is architecture
independent. `fxrng_push_seed_generation` updates are immediately visible through
that alias; there is no cached or periodically copied generation. The final
4 KiB of the guest's existing 16 KiB shared span holds this alias. The other
three pages contain authored x86 sigcode and the disabled record. Mapping failure
releases the extra object reference, and fork retains the alias with shared
inheritance. Surrounding native shared-page bytes are readable data through
this alias; they are not advertised as a guest code entrypoint or timehands.

The narrow comparison policy for these capabilities is: compare their presence
and aux order/length exactly; compare the timekeep record's public layout,
version, disabled state and syscall fallback rather than requiring an enabled
amd64 hardware clock; compare FXRNG's layout/version and live generation behavior
rather than cross-machine generation numbers. Only these two capability pointer
values may use their validated guest shared-page locations as identities. This
policy does **not** exempt stack pointers, `AT_ENVC`, argv/envp, mmap results,
syscall pointers, signal state or RFLAGS. The raw field diff still reports both
aux pointer differences, and the existing differential verdict is intentionally
unchanged: the old `xlate_auxv` fixture dumps pointers without reading either
record, so those old captures cannot prove this capability policy on target.
A dedicated guest read/fallback/generation witness is still needed before
turning that policy into a green target comparison.

Host coverage executes FreeBSD's actual `binuptime` reader and
`fxrng_push_seed_generation` writer against the production mapping adapter.
It checks the public x86 structure/MD offsets, disabled fallback without touching
a counter, 100 successive generation updates through the same alias, read-only
maximum protections, shared inheritance and reference cleanup after map failure.

### mmap search and remaining launch metadata

The old ARM retry started every search at `XI_GUEST_MINUSER`, even after a
nonzero native hint had failed above the stack. An initial ARM search could
also succeed at the wrong address, bypassing that retry entirely. The new ARM
anonymous/guard path selects its guest hole **before** calling `kern_mmap`.
It applies public `kern_mmap`'s heap exclusion, then `vm_map_find_min`'s upward
first pass and default-address fallback, with the existing 16 KiB/requested
alignment. `MAP_32BIT` uses its own ceiling/default. The floor and guest ceiling
remain enforced, and ARM host reservations remain above that ceiling. Exclusive
claims preserve concurrent native mappings; resource errors do not trigger an
unbounded scan. Device/direct mappings retain their existing single invocation.

Guest anonymous clustering has separate address-space state, protected by the
existing aspace lock. XI captures a guest-usable inherited `anon_loc` before
runtime allocations can affect host clustering. Copying fork copies that cursor;
RFMEM shares it with the address space. Tests cover the primary path, repeated
requests and hole reuse, synthetic heap/default hints, alignment, collisions,
floor/ceiling and fork ownership.

There is still an input gap to exact **historical** address parity. Public
`exec_new_vmspace`'s reuse path retains `vm_taddr`, `vm_daddr` and `anon_loc`;
`imgact_sce` does not replace the native launcher's text/data metadata. The ARM
and amd64 `jexec` ELF layouts need not have the same data base. The new search
uses the same formula with its actual inherited metadata; it does not prove
those metadata values equal the archived amd64 run's inputs. The archive has no
native launcher ELF/program headers or pre-exec VM metadata. A rounded mmap
result cannot uniquely reconstruct them. No observed data base is hardcoded and
no mapped address is normalized. Resolving this last input difference requires
binding a native launcher VM profile (including inherited cluster) to the
calibration, or a separately reviewed common exec-metadata policy with a new
native oracle. It is not represented as a completed parity fix.

### RF and host verification

XI preserves imported RF through queue draining and clears it immediately before
engine execution. The pinned engine already masks RF in PUSHF and SYSCALL flag
images, but leaves its stored system bit set across ordinary instructions.
A pending interruption or code-space boundary that executed nothing restores RF
before another queue drain. The host regression runs interpreter and JIT paths
with ordinary entry instructions, PUSHF, CALL/RET and a first-instruction SYSCALL;
it checks the stored flags and R11 as well as the no-execution boundaries.
The x86jit checkout and all saved-flag comparison masks are unchanged. This
adapter uses the pin's existing compiled instruction accounting for M3 witness
runs, including forced regions. Without that accounting, a compiled self-loop
could return to its entry RIP without changing either exported progress counter
and incorrectly resurrect RF. A deterministic RDTSC-source callback requests an
interrupt inside an actual compiled block/region which jumps back to its entry;
the regression requires compiled progress and RF clear. Ordinary C1 timing
configuration remains unchanged. Outside the M3 witness profile, compiled
accounting remains optional: arbitrary same-RIP interruptions without a progress
counter are still outside this repair's proven contract.

Validation: the final combined host Python run reports **249 tests: 245 passed,
four optional private-input tests skipped**. It includes A2 construction and
replay, mmap, A1's amd64/arm64 C syntax gates, exec/shared data, the field diff
with the private `int-all-04`/native-archive replay enabled, copying/shared fork,
production signal transport/pending selection, runner/capture transport and
M3 integrity tests. A final construction-only rerun after the logout prompt
handshake also passes. The signal transport harness now extracts only its
production exec hook; its old broad slice accidentally pulled in the unrelated
exec-stack include. The object-tree-dependent native-header method is excluded
from the final combined run; the A1 source/header syntax gate covers both
architectures without generated object-tree headers.

`cargo test --offline --locked --workspace` passes **222 unit/integration/doc
tests** with `X86JIT_DIR=~/src/unemu-org/x86jit-pins/4995c39`, a private Cargo
target directory and TMPDIR in a unique directory inside this worktree.
`RUSTC_WRAPPER=` bypasses the sandbox-blocked host sccache wrapper. Existing
x86jit declaration warnings remain. Scratch outputs are removed at handoff.
No kernel or
image build, VM, commit, push, architecture/ADR change, pin/patch edit, x86jit
write or retail-kernel access is part of this continuation. Beads show/claim
again failed at the shared workspace gate and Dolt LOCK; no bead was changed,
closed or synced.

### Second parity pass reverted (2026-11-09 23:40)

The second pass (integration 1384826d) was reverted after two VM runs.
Its arm64 kernel made `execve` of original mini-syscore fail with EINVAL
in the S24 mini run (m8a-mini-04, `exec-failure 22` right after the image
map), and its getty/login launch emulation stopped the A2 job before any
fixture (int-all-06, `pam_acct_mgmt(): Authentication error`). The first
pass (exec stack, sigcode offset, fault RF, suspend_rep retry) stays. The
remaining differences (launch environment, AT_TIMEKEEP/AT_FXRNG, mmap
placement, RF retirement) need a smaller change each, validated in the VM
one at a time.
