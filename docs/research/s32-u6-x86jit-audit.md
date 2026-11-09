# S32 packet U6: x86jit 7f6ba66 integration

Source base: `spike/s32-m3t2-u6`,
`3d3eade0d3bb9ee19e94f4b50511ea1d72fc5cbb`, with U5 at
`b65b96973cc8cf2815855820b9f1129f106209de`. This is a source/host-test
handoff, not a measurement of the parent branch's concurrent VM run.
No commit, production kernel/image/runtime build or VM execution was performed. The
supplied clean upstream checkout was read-only; Cargo outputs stayed in this
worktree. No Sony kernel, binary or disassembly was consulted.

## Upstream audit

Reviewed the complete production diff, changed architecture inventory and new
integration tests in
`b65b96973cc8cf2815855820b9f1129f106209de..7f6ba6661d1d6d3660823148a5e4f36dbb6a2475`.
There are exactly two commits:

| Commit | Upstream behavior | Local consequence |
|---|---|---|
| `b34e53e` (xj-ir6.20) | Adds explicit source-ID construction, monotonic allocator cursor read/seed and errors for duplicate/reserved IDs, rewinds and exhaustion. The mutex/allocated-ID registry is shared by VM forks; dropped IDs remain reserved. Explicit unused IDs below a seeded cursor remain possible. Automatic allocation never wraps. Existing constructors retain their signatures. | Compile existing automatic constructors unchanged. No local source-ID, CPUID, CPU-source, fork/rebuild or topology consumer adaptation; M3t-3 owns that work. |
| `7f6ba66` (xj-ir6.19) | Adds owned `InterruptionEvidence` after `Exit::Interrupted`: deferred yes/no, section-kind union, completed-section count. Clears accessor at every `run()` entry, including unwinding; other exits expose None. Evidence for a still-pending request survives unrelated exits internally. | Read only on Interrupted, before re-entry, through the common dispatcher used by main/adopted guest threads. Never reuse evidence from CodeSpaceExhausted or another exit. |
| `7f6ba66` | Marks Lift, Compile, Publish, TierUpWait and RegionBuild around actual engine operations. The owner alone writes the section word; requesters still touch the separate dispatch word through one lock-free atomic RMW. Consumption preserves SMC/backend notification bits. Sections finish before the returned evidence is consumed. | Preserve the callback's pre-obtained ExitRequest and normal host-PC return. No callback locks, formatting, allocation, CPU-state access or extra requester operation. Advance the literal X1 build confirmation after inspecting `request_exit`. |
| `7f6ba66` | Counts completed sections that observed a pending request at their closing dispatch load; nested sections count separately, and a section entered with a request already pending also counts. Count saturates at 2^48-1. Cache-hit execution has no section-word access. TierUpWait means submission/draining, not awaiting background compilation. | Transport the actual bool, all five known kinds and count. Do not call count a requester count or a duration, or infer notification-at-section-entry ordering, a particular Cranelift mutex, background-worker completion, or executed tier from it. |
| `7f6ba66` | `test_support_hold_compile(duration)` bounds each synchronous materialization hold to <=1s, before its backend callback; exposes an Acquire-polled flag. Zero disables it and VM forks omit it. It includes interpreter materialization and inline tier-up, not background compiler work. | Only a valid explicit M3 test-hold profile installs a 100ms hold before VM sharing. Ordinary/C1 execution installs none. A hold supplies an opportunity, not proof. Host tests poll the actual upstream flag, request under the hold and check a second cold vCPU afterward. |

The production changes are confined to core VM/interruption/exit/export code.
The range changes neither Cranelift code generation nor fault metadata, split-store
policy, paging, guest CPU state layout or the Exit variants. U5's precise-store
and path/caller requirements remain intact. No permanent local engine fork.

## Local diff and causal binding

`X86JIT_COMMIT`, X1's literal confirmation and the ignored local dependency
symlink select the supplied clean checkout. The only local call to the upstream
hold API is in `m3_witness::configure_compile_hold`, gated on valid M3 flags,
witness0x400 and new hold0x2000. The M3 flag mask becomes0x3c00. C/Rust constants,
flag validation and ABI parity probes cover the extension; all shared structure
layouts and XI version4 remain unchanged.

REPORT21 (`XI_REPORT_M3_INTERRUPTION`) is a scalar report immediately after
Interrupted, before REPORT20/POLICY and REPORT13/EXIT. Payload: a=deferred0/1,
b=kind mask (lift1, compile2, publish4, tier-up wait8, region build16),
c=completed-section count. The kernel validates the envelope under the existing
registered-thread/frozen-witness gate. The report neither copies guest state nor
changes dispatcher phase, consumes a host token, admits a signal, checkpoints or
acknowledges a suspend. Ordinary execution emits no new report.

M3t-1 adds `interruption admission token deferred kinds count` to its existing
version1 grammar. The observer associates the current authored cell/admission
and last successful async token, then clears pending return identity on each
engine export. The decoder requires that the async token was created after this
admission, before its build, returned successfully, and has not supplied evidence
before. Historical event-only `deferred` records still decode but never supply
compile proof. At least one owned deferred=yes row containing compile is required
per async/spin cell/profile. Existing exact-state, delivery, 417, recovery and
actual execution checks remain required independently.

M3t-2 extends private v2 with
`interruption req epoch token host after deferred kinds count`. Begin writes
associate numeric authored cells only. Request admission records the cell;
markers never produce witness/assertion rows. The decoder requires the owning
target, current request/registration epoch, its actual notification, matching
successful async host-return and the next normal engine export. To discharge
compile deferral, that export must lead to this request's actual checkpoint
readiness, with no witness replay/reuse. Every expected authored cell needs at
least one such accepted request. Original-core detailed admitted case IDs are
checked separately; stress aggregates cannot supply deferral proof. Snapshot,
actual repeated634, held-state, normal633 continuation and existing guard-order
checks are retained. Other captures can observe deferred=no or noncompile kinds;
those facts never discharge compile deferral. Malformed/unbound/replayed evidence
fails; absent real overlap stays NOT EXERCISED.

## Cells now required

These are scheduled obligations, not new live PASS claims:

- M3t-1 `xlate_sig_async` and `_public`, async/spin, interpreter/block/region.
  The runner selects `interpreter_deferral`11264, `block_deferral`9216 and
  `region_deferral`13312 while keeping the capture's underlying tier identity.
  Each needs deferred=yes and compile bit2 bound to an authored signal. Region
  still needs its separate nonfaulting execution identity.
- M3t-2 `xlate_suspend_compile` and `_public`, `actual-compile-guard`, with
  `compile-deferral` flags9216. This replaces both static placeholders with
  real scheduled captures. The fixture publishes readiness in the block before
  a distinct cold loop, avoiding the existing exact fixture's heartbeat warmup.
  Its accepted632 request must carry deferred=yes and compile bit2 through the
  full notification/return/engine/checkpoint chain. It checks the cold boundary,
  retained R12/R13, stopped progress, repeated full634 bytes, exactly-once
  post633 continuation and a new guest vCPU entering a second cold block through
  the same VM/backend. Its native/interpreter/block baselines are also scheduled.
  Raw artifacts run before their public pairs. No firmware was accessed here.

The hold delays synchronous materialization only. Existing exact/REP/wait/core
profiles retain their original warm/entry-ready behavior and stress counts;
they are not required to manufacture compile activity. The dedicated cold cell
makes the request while a new section can be held. If it misses real compile
overlap, it stays NOT EXERCISED; no request retry or weakened state predicate
converts that to success. Compile-profile timing is separate from warm latency
legs. No hold timing is an acceptance oracle.

## Remaining NOT EXERCISED and blocked work

No FreeBSD live cell was measured in U6. Required compile-deferral cells above
are still **unmeasured** until matching captures exist. The API/host tests do not
establish FreeBSD AST/host-frame ordering, exact JitBackend mutex ownership,
live backend-resource reuse after guest633, DTrace compilation or latency acceptance.
The upstream count does not generate synthetic guard-enter/release events.

U5's other gaps remain unchanged, raw/public separately:

- M3t-1 block/region exact/fetch-straddle fails during lifting before compiled
  execution. Interpreter and actual LifterFetch remain required.
- M3t-1 nonfaulting block/region cells without actual interrupted compiled-PC
  evidence: wait/eintr, wait/restart, wait/restart-edit, nested/same-ast,
  shadow/query, shadow/ignored-blocked, shadow/nodefer, shadow/action-mask,
  shadow/reset-dfl, coherence/rewrite, coherence/remap, coherence/reprotect.
  Region also lacks nonfaulting unit identity for async/spin. No new successful
  return/path or direct-link execution API was introduced by this range.
- M3t-2 chain/region/helper for the existing six authored non-driver cells,
  the new actual-compile-guard cell, and original core. Existing cells are
  exact-es-clear, exact-es-set, rep-progress, masked-read, sigsuspend-mask and
  active-handler. Block helper/native-wait requests (notably rep-progress,
  masked-read, sigsuspend-mask and original waits/helpers) still need their own
  actual compiled PC; a compile-deferral row cannot substitute. Running samples
  in exact-es-clear/set and active-handler retain real block witness obligations.
- Remaining controlled cases: internal-target, lifecycle-driver, before-run,
  checkpoint-to-run, exit-consumption, fault-token-then-suspend,
  suspend-token-then-fault, signal-token-then-suspend, suspend-token-then-signal,
  entry-admission-race, final-return-race, early633-ECANCELED, requester-EINTR,
  owner-exit, target-exit, replacement-generation,
  registration-revoke-and-TID-reuse, SIGKILL, SIGSTOP-SIGKILL,
  host-helper-normal-PC-return. The old actual-compile-guard placeholder is now
  the real compile-deferral capture requirement; no independent mutex chronology
  is claimed from it.
- Full original-suite acceptance remains BLOCKED by M3t-3 fork/exec/debugger.
  Existing cold/contention separation, >=1000 accepted warm samples per required
  tier, native XSAVE/AMD calibration, observer sensitivity and timeout accounting
  remain unmeasured. No arm64, full-suite or latency pass is inferred.

## Validation and tracking

Final checks:

- 243 distinct selected host tests passed:132 focused M3/path/C1/report checks
  and111 additional build-free trace/lint/M2t-3/translated-suspend regressions.
  Six selection/lint checks were repeated after adding the cold fixture. Its
  final boundary adjustment was rechecked by the fixture host suite. These
  include production C adapter/ASan/UBSan predicates, FreeBSD C syntax-only
  checks and authored assembly parsing; no target image was built.
- Cargo workspace:148 tests passed (9 c1gate,23 c1run,113 runtime,2 ABI and1
  C/Rust parity probe). The new real-engine test covers interpreter/block/region
  compile deferral, owned report contents, subsequent immediate no-deferral,
  clearing on re-entry and second cold-vCPU progress. The common dispatcher
  test verifies REPORT21 before its engine export/checkpoint. Existing upstream
  runtime-symbol warnings remain.
- Pinned upstream:23 tests passed (9 deferred_exit,1 exit_request_signal,
  9 source_ids,4 interruption unit tests). These check real compile holds,
  lock release, immediate/stale/unwind/coalescing/saturation behavior, background
  submission, source-ID compatibility and a no-allocation signal requester.
  They are host tests, not FreeBSD suspend measurements.
- Generated observer equality/source-order/provider lints, ABI parity, selected
  Rust formatting, shell syntax and `git diff --check` passed. Upstream stayed
  clean; HEAD stayed3d3eade0. No production build, VM, commit or remote sync was run.

Commands (all Cargo commands offline/locked):

```sh
runtime/orbis-xlate/build.sh --link-only --x86jit "$HOME/src/unemu-org/x86jit-pins/7f6ba66"
PYTHONPATH=tests/orbis python3 -m unittest test_fault_paths test_m3t1_fixtures test_m3t1_witnesses test_m3t2_fixtures test_m3t2_observer test_xi_m3_report test_xlate_trace.M3Integrity test_c1
PYTHONPATH=tests/orbis python3 -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints test_xlate_trace.M2t3Trace test_thread_suspend_xi
PYTHONPATH=tests/orbis python3 -m unittest test_xlate_trace.XlateTrace.test_shell_and_plan_without_vm test_xlate_trace.XlateLints
PYTHONPATH=tests/orbis python3 -m unittest test_m3t2_fixtures
RUSTC_WRAPPER= cargo test --manifest-path runtime/orbis-xlate/Cargo.toml --offline --locked --workspace
CARGO_TARGET_DIR="$PWD/runtime/orbis-xlate/target/upstream-u6" RUSTC_WRAPPER= cargo test --manifest-path "$HOME/src/unemu-org/x86jit-pins/7f6ba66/Cargo.toml" --offline --locked -p x86jit-tests --test deferred_exit --test source_ids --test exit_request_signal
CARGO_TARGET_DIR="$PWD/runtime/orbis-xlate/target/upstream-u6" RUSTC_WRAPPER= cargo test --manifest-path "$HOME/src/unemu-org/x86jit-pins/7f6ba66/Cargo.toml" --offline --locked -p x86jit-core interruption
```

Beads remains unavailable: `bd prime` and `bd show op-xe1.26.18` cannot open the
shared Dolt database (`openat LOCK: operation not permitted`); workspace-gate
acquisition is also denied. The project/global Beads SKILL.md paths are absent.
No database was replaced, no bead closed and no remote sync attempted. Supervisor
handoff: attach this note and validation results to op-xe1.26.18, then run the
matching build/VM gate serially after the in-progress parent run finishes.

Proposed architecture amendment for supervisor review: translated suspend and
async acceptance require owned post-Interrupted compile-section evidence bound
to the request, independent of actual execution-path proof. The compile hold is
exclusive to explicit test profiles; the source-ID rebuild APIs remain M3t-3 work.
No files under `docs/architecture/`, `docs/adr/`, `tools/pins`,
`tools/build/patches` or `freebsd-src` were edited.
