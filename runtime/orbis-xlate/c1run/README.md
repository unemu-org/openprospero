# C1 standalone compute runner (packet R)

BSD-2-Clause spike tooling, source-only handoff, 2026-11-06. This packet contains
no C1 measurements. The normal translator entry still constructs its original
eager backend; exporting `c1_config` and `c1_metrics` does not enable measurement.
The standalone engine requires the explicit `engine` Cargo feature. Default
`cargo test -p c1run --lib` builds only dependency-free portable code.

The runner loads the exact packet F static ELF used by the native TCG leg into
x86jit-owned flat memory. Guest addresses are offsets into that backing, including
on macOS; they are never requested as host identity addresses. Only LOAD regions
and a private 64 KiB stack per approved vCPU are guest-mapped. The total backing is 64 MiB. Headers,
file ranges, page overlaps, permissions, entry and an exact ordered LOAD whitelist
are checked before constructing the VM. Dynamic/interpreter/TLS segments are
rejected. Our own `sce.ld` executable type and 64-byte process-param metadata are
accepted as inert metadata, without a Sony loader or syscall emulation layer.

This is a trusted own-fixture harness, not isolation for arbitrary x86 binaries.
The pin's compiled memory paths retain their documented backing/permission
limitations. Only reviewed source-owned images, approved manifests and the
supervisor's verified clean dependency pin belong here.

## Fixture contract and preparation

R reads packet F's `openprospero.c1-fixtures.v1` contract, from the sibling worker's
source at handoff. Integrate F before preparing a plan. No sibling-worktree path
is encoded in the implementation. `prepare.py` imports the integrated
`tests/orbis/c1_fixtures.py`, verifies all recorded source/contract hashes, matches
the selected cell to its reference arithmetic and verifies the static ELF hash.
It derives a narrow key=value runner manifest and refuses to overwrite an
existing output. Run preparation successfully into a fresh path before invoking
the runner; retain its exit status. The Rust loader independently checks the ELF
fingerprint and LOAD whitelist. Keep the original JSON, derived plan and image
together. The result records all three hashes.

The runner implements F's raw-register markers exactly:
`getppid(0x31463143, sequence, workload_id, N, warmup, 1)`, with sequences
1=READY, 2=START, 3=END. A synthetic return value 1 is ignored by the payload.
After END, one `write(1, guest_buffer, 80)` must contain F's ten little-endian u64
fields, with matching actual/expected checksum, work, N, warmup and status zero.
Then `exit(0)` succeeds. Unused write/exit argument registers are intentionally
ignored, as in the real syscall ABI. Every other call, trap, fault, extra record,
bad result or marker error fails the invocation. Nothing is forwarded to a host
syscall. There are six ordinary CPU workloads, including F's zero-work empty control;
libkernel timing twins belong to the real embedder, never to c1run.

Supervisor example, **not executed by this worker** (paths are illustrative):

```sh
python3 runtime/orbis-xlate/c1run/prepare.py \
  --fixtures /private/tmp/m2t2/R/build-001/c1-fixtures.json \
  --elf /private/tmp/m2t2/R/build-001/extra/root/orbis/xlate_c1_static_integer_warm \
  --workload integer --temperature warm \
  --out /private/tmp/m2t2/R/integer-warm.plan
```

The narrow manifest is version 1, `fixture=xlate_c1_static`, `protocol=c1-f1`,
with SHA-256 values `elf_sha256` and `fixture_manifest_sha256`, integer fields
`entry`, `workload`, `iterations`, `expected_work`, `expected_checksum`,
`payload_instructions`, a `temperature=warm|cold`, and repeated ordered
`load=offset,address,file_size,memory_size,ELF_flags` rows. Numbers are decimal or
`0x` hex. Unknown and duplicate scalar keys fail. It is an approved image
allowlist, not a user-supplied way to run unrelated executables.

## Configuration shared with H/G

`xlate/src/c1_config.rs` is the common portable interface; c1run includes the same
file. `Config::plan()` validates the instrumentation policy before VM creation.
H/G can consume it without activating any ordinary translator behavior.

| Mode | Optimization | Block threshold | Background | Regions |
|---|---|---|---|---|
| E0 | None | eager | off | off |
| E1 | Speed | eager | off | off |
| T | Speed | 50 | off | off |
| R | Speed | 50 | on | 16 blocks / 256 instructions |

R forms regions at the same threshold (no additional adaptive region threshold).
There is no optional block-background mode or environment-driven policy here.
Host code generation uses `HostTarget::Native`; guest CPUID comes from the
separate oracle snapshot. H owns any XI bit assignments, sysctl allowlists,
save/restore and report transport. R assigns no new ABI numbers and adds no
production knobs. Existing `run.rs` per-dispatch STATS is unchanged: it must not
be relabelled process-wide when H integrates multithreaded measurements.

`primary` requires count and observer off. A disabled observer creates no counter
allocation/callback/observer lock. Diagnostic lock telemetry is independent.
Instruction counting is enabled only when explicitly requested. Boundary clocks and cooperative
execution-budget checks are still inherent runner overhead. Keep that overhead
distinct from instrumentation, pair the empty bracket, compare to the HVF leg,
and bound the address/dispatch differences from `identity_vm`. No observer is
substituted for packet X's real lock telemetry.

Ordering is explicit: `full-tso` requests the pin's `FullTso`; `entso-verified`
requests `Fast` only after supervisor verification of EnTSO on **every** guest
CPU. The latter option is refused outside arm64 FreeBSD. It records an external
attestation, not a hardware-register measurement. FullTso's helper/interpreter
ordering gaps at this pin remain residual correctness work; these single-vCPU
own compute fixtures cannot establish multithreaded ordering conformance. Do
not label a macOS control as an EnTSO-equivalent result.

## Oracle CPU snapshot

Supply the same frozen **guest** EPYC-Rome-v1 CPUID/XCR0 snapshot on every runner
leg. The HVF host CPU stays Apple `host`; host code generation stays native.
The supervisor must export and validate this snapshot against the freshly
calibrated native oracle after the main pin change lands. There is no measured
snapshot in this packet. Never use the invented unit-test values as calibration.
The parser checks shape/duplicates and indexed-leaf invalid replies; the
supervisor validates the snapshot's actual CPU identity and enumeration coverage.
Its SHA-256 is recorded for H's manifest/config matching.

The strict text schema is:

```text
c1_cpuid=1
profile=EPYC-Rome-v1
xcr0=<oracle xcr0>
fallback=<eax>,<ebx>,<ecx>,<edx>
constant=<leaf>,<eax>,<ebx>,<ecx>,<edx>
indexed=<leaf>,<subleaf>,<eax>,<ebx>,<ecx>,<edx>
invalid=<indexed leaf>,<eax>,<ebx>,<ecx>,<edx>
topology=<0xb or 0x1f>,<terminator subleaf>,0,0,<terminator subleaf>,<x2APIC ID>
```

Repeat constant/indexed/invalid rows as appropriate; a leaf cannot be both
constant and indexed. Every indexed leaf needs exactly one invalid reply or
one topology record. A topology record captures the first level with zero
ECX[15:8]; it replaces the `invalid` row for that leaf. Supply contiguous
`indexed` rows for the valid levels before the terminator, with ECX[7:0]
equal to the subleaf and nonzero ECX[15:8]. Do not supply indexed rows at or
after the terminator. The runner preserves the valid rows and expands the
terminator through subleaf 255 using the translator's shared rule:
EAX=EBX=0, ECX=subleaf, EDX=the terminator's x2APIC ID. An absent all-zero
topology leaf can still use a constant row.

**N3 CPUID snapshot divergence** (also in `../XI.md`): topology inputs above
255 receive the fixed first-invalid reply, `[0,0,(terminator+1)&255,x2APIC ID]`,
instead of echoing the requested input's low byte. The pinned table API has
no dynamic fallback. The exporter must verify the architectural echo rule
even for its sampled inputs above 255; the schema records the bounded
expansion and does not claim full 32-bit input fidelity.

Include constant leaves 0, 1 and 0x80000000 and the rest of the oracle's supported
leaf ranges. Omitted leaves use `fallback`, which must match the oracle. XCR0
must include x87/SSE. Numeric fields accept decimal or hex; placeholders above
are intentionally not runnable CPUID data.

## Supervisor builds and runs

No engine build or execution was performed by R. First integrate F, H/G and any
approved X API/pin change, then freeze hashes. The existing `build.sh --link-only`
can establish the dependency symlink after verifying the clean approved pin.
The new engine build script independently checks the clean actual dependency
HEAD against `X86JIT_COMMIT` and embeds that actual hash. R edits no pin or
upstream source. The portable tests skip that Git check and all upstream builds.

Build `c1run --features engine` serially on macOS and for native FreeBSD arm64
and amd64 with the supervisor's existing sysroot/linker setup. A representative
macOS build command is below; use the corresponding Cargo `--target` and native
FreeBSD link configuration for guest artifacts. Do not use the translator's
low-address image-base linker settings for this ordinary standalone program.

```sh
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m2t2/R/engine-target \
  cargo build --offline --locked --release \
  --manifest-path runtime/orbis-xlate/Cargo.toml -p c1run --features engine
```

All options below are mandatory. Pilot iteration counts in F before freezing
the retained cells; the runner never adapts guest work. Prepare the same empty
cell with equal N/warmup/config for subtraction. A representative invocation:

```sh
/private/tmp/m2t2/R/engine-target/release/c1run \
  --elf /private/tmp/m2t2/R/build-001/extra/root/orbis/xlate_c1_static_integer_warm \
  --manifest /private/tmp/m2t2/R/integer-warm.plan \
  --cpuid /private/tmp/m2t2/R/oracle.cpuid \
  --mode E0 --count off --observer off --timing primary \
  --ordering full-tso --timeout-ms 60000 --block-limit 1000000000
```

The timeout is a cooperative elapsed-time check between finite 100,000-block
quanta; it does not preempt a stuck compiler/helper. The block limit conservatively
charges a whole requested quantum even when a syscall exits early. Neither is
an instruction counter. Also apply a supervisor process timeout. Both settings
and charged budget are recorded; keep identical settings across matched legs.

Demonstrate checksum/work equality against native F static runs on Mac TCG,
then c1run macOS/HVF, E0 first and E1/T/R only after it passes. Check all six
workloads warm/cold, the actual F ELF headers, raw register preservation, success
and failure paths, CPUID equivalence and count invariance. Confirm no observer
or count code is enabled in primary runs. Quantify count/observer overhead using
separate matched diagnostic invocations (`--timing diagnostic --count on` and/or
`--observer on`). Reconcile source payload counts with measured whole-bracket
instructions, including startup, marker setup, call/return and result-store work.
Do not divide corrected time by a mismatched source instruction denominator.

Retain all invocations/invalid attempts and do the design's three serialized
sessions with ten retained repetitions per valid cell, paired empty controls,
three independent count runs and separate compile/lock diagnostics. H handles
pairing, session aggregation and signed empty subtraction. E0 remains the
baseline until correctness and work agree; a faster mode is not auto-promoted.

## Result and metrics semantics

Successful stdout is schema-1 key=value data; failure emits `valid=false` and
an error on stderr with exit 1. The caller must retain both streams and status.
`boundary=compute-only-runner-dispatch`, `publication=not-applicable` and
`address_mode=flat-offset-owned` prohibit treating it as an XI/gate result.
Markers are timestamped when received after `Vcpu::run` returns a syscall exit,
not in a kernel probe. START→END includes START return, payload and END setup;
the raw interval is always retained. `timed_corrected_ns=UNMEASURED` means H
must join the matched empty cell and retain signed subtraction.

Compile/observer snapshots have process scope (one VM/backend); call and instruction
phase totals belong to the receiving vCPU. Ordinary runs use one vCPU. Incoming calls are counted
before sampling: phase call totals are 1/2/3; successful exit totals are 5;
timed calls are END minus START = 1, not a payload syscall. Phase timestamps are
relative to runner execution start after loading/seeding, not exec/VM boot.
`process_at_exit_*` is sampled before waiting for background compilation;
`process_after_drain_*` is sampled after it, without adding drain time to guest
wall time. `timed_*` is END minus START. These are alternate scopes, never
addends. Shared `compile_ns` includes lock waits and observer time and overlaps
background execution; never subtract it from wall time as pure execution.
Observer unit/byte counts measure successful publication, including recompiles;
they are not unique guest blocks. The independent observer and compile counter
are not an atomic joint snapshot during background compilation.

Count/observer values disabled in a run are `UNMEASURED`, not measured zero.
The pin's executed counter includes interpreted instructions and compiled block
entry counts (helpers included as their guest IR operations); faults/interrupted
REP can overcount tails and are invalid for these cells. Source payload counts
are recorded separately. Failed compile attempts and backend fallbacks are not inferable from successful
observer counts and remain UNMEASURED. Diagnostic lock holds/waits use the adopted
c43bbe0 API (unchanged from 024003f) and the versioned transport below.

Publication/native-svc is G's labelled proxy; real arm64 XI remains a later
integration dependency. No measured contention result, full libkernel run,
frame/boot projection, memory-limit validation or C1 completion is claimed by R.
For H's future real embedder metrics, `c1_metrics::Snapshot::since` and
`Phases::mark` provide checked process-snapshot/phase arithmetic, without
summing shared compile totals across threads. Wire process call atomics and
phase transport only in the explicit measurement path, leaving ordinary STATS
compatibility intact.

The owner decisions are retained: budgets 33.3 ms then 16.7 ms; no new early-stop
threshold; about two supervisor days; translator <=25% of guest RAM (1/2 GiB at
4/8 GiB), AOT cache <=2 GiB; boot criterion (c) is arm64 translated ShellUI boot
no slower than current amd64 TCG. R uses no AOT cache and does not measure peak
translator memory; its small backing is not evidence of those product limits.
Beads tracking was unavailable (`openat LOCK: operation not permitted`); no
issue was created/claimed/closed. No commits or pushes were made.

## Diagnostic lock transport and two-thread contention

Every `--timing diagnostic` invocation enables `JitBackend::set_lock_telemetry`,
independently of count/observer. Primary timing explicitly disables it and emits
`lock_hold=UNMEASURED` / `lock_wait=UNMEASURED`, with no lock snapshot read/reset
or histogram serialization. Setup finishes and the backend is quiesced before a
single diagnostic `reset_lock_telemetry`; there are no per-phase resets.

Diagnostics emit `lock_hold=VERSIONED` / `lock_wait=VERSIONED` and two coherent
records, `locks_at_exit_*` and `locks_after_drain_*`. Each has
`schema=openprospero.c1-lock.v2`,
`scope=process-cumulative-completed-acquisitions`, and explicit Boolean `drained`,
`empty`, `saturated`. At-exit is sampled after all guest workers exit, before
waiting for background compilation; after-drain follows `wait_idle`. The first
snapshot contains completed acquisitions only, including failed compilations and
unwinds; it does not claim pending samples. Draining the compile worker does not
change guest wall time or prove a general-purpose backend drain contract.

`<prefix>_row_0=1,empty` is numeric payload version 1. Rows 1..105 are the existing
`c1_metrics::lock_payloads` layout: three 35-row groups in `compile_serial`,
`default_module`, `nondefault_module` order. Each group carries
`acquisitions,0`, `hold_total_ns,wait_total_ns`, `hold_max_ns,wait_max_ns`, then
32 `hold_bucket,wait_bucket` rows. Buckets are noncumulative: zero; [1,2), [2,4),
... [2^29,2^30); [2^30,infinity). Every counter saturates at u64::MAX. Empty means
measured zero acquisitions, distinct from UNMEASURED; saturated quantiles may
remain UNMEASURED or UNBOUNDED. Serial holds include nested module waits/holds.
Never sum lock groups, thread samples, or at-exit and after-drain snapshots.
`c1.parse_key_values(..., kind='c1run')` validates both records and retains the
at-exit record as `locks`, with the alternate snapshot under `locks.after_drain`.

`build.py --c1-only --c1-workload contention` explicitly adds the owned workload
ID 9; the default six-workload selection stays unchanged. Both warm and cold
variants have two disjoint 1,024-block chains. N, checksum, payload instruction
count and work in the manifest are **per thread**, identical for IDs 0 and 1.
The same assembly leaf template expands into distinct guest PCs; neither chain
calls the other. Optional warmup precedes the barrier. The dynamic CPU twin uses
two libkernel pthreads and a libkernel barrier outside the measured brackets.

Prepare its static image with `--workload contention --temperature cold|warm`.
The resulting manifest uses `protocol=c1-f2`; workload 9 alone authorizes exactly
two host threads, each owning its vCPU, stack, record and protocol state while
sharing **one Vm, cache and JitBackend**. No global host mutex encloses dispatch.
The runner rejects primary timing for this workload before constructing the VM.
Use the usual mandatory CLI with `--timing diagnostic`, E0 first, then E1/T/R;
count/observer switches remain independent. Keep the outer process watchdog.

F2 markers retain six registers: `getppid(magic, sequence, 9, N, warmup,
2|(thread_id<<32))`. Sequence 4 is a runner-only rendezvous after READY/optional
warmup and before START; the host returns zero only after both arrivals. Each
thread then follows START, END, one 80-byte write and exit(0). Result words use
version 2 and the final reserved word carries thread ID. Calls remain allowlisted;
thread creation syscalls are never guest-controlled. A bounded, cancellable host
barrier releases a waiting peer on error/unwind. All host workers are joined
before reporting failure; cooperative budgets cannot preempt stuck compiler code.

Contention stdout uses `c1run_schema=2`, `threads=2`,
`snapshot_scope=process-cumulative-shared-vm`. `thread_0_*` and `thread_1_*` carry
IDs, barrier timestamps, checksum/work, READY/START/END boundaries, their phase
snapshots, timed deltas and exit timestamps. Local phase calls are 1/3/4, exit
calls 6 per thread; authoritative process exit calls are 12. Instructions are
local to a vCPU and are summed only for process instruction totals. Compile and
observer phase values are shared snapshots, never summed between threads.
`contention_raw_ns=max(END)-min(START)` is the joint span; the parser rejects an
additive interval and START before either peer's barrier. The one pair of lock
records belongs to the shared backend. Ordinary primary stdout remains schema 1.
The existing sparse XI plan refuses workload 9; run the shared-VM c1run diagnostic
on TCG amd64 as well as HVF/macOS, keeping its runner boundary distinct from XI.

Supervisor follow-up: review this source diff, build the engine and own fixtures
serially at the approved pin, inspect both leaf bodies and imports, calibrate both
thread checksums/markers/barrier and nonzero lock distributions on all three runner
legs, then freeze new hashes before V2/V3. Retain six single-thread primary rows
and put contention plans in a separate diagnostic directory. The original private
RUN kit hardcodes dcbfc0e5, uses a preparation workaround and selects every plan
for primary timing; update those controls before using new artifacts. Preserve
existing V1 evidence; no full-gate rerun is implied. Runtime builds/measurements,
real arm64 XI, and C1 completion remain supervisor work.

## Lightweight validation

```sh
RUSTC_WRAPPER= CARGO_TARGET_DIR=/private/tmp/m2t2/V3FIX/target \
  cargo test --offline --manifest-path runtime/orbis-xlate/Cargo.toml -p c1run --lib
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover \
  -s runtime/orbis-xlate/c1run -p 'test_*.py'
```

These tests exercise invented ELF/CPUID metadata, SHA-256 reference vectors,
invalid configuration/CLI, marker/result rejection, source-manifest reference
matching and checked phase attribution. They neither build nor run a fixture,
translator, kernel or VM. The engine adapter requires supervisor build validation.
