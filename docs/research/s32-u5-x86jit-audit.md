# S32 packet U5: x86jit b65b969 integration

Source base: `spike/s32-m3t2`, `f4e790c6dd9d49b735ef9079ea6fa5496ba3252c`.
The supervisor's prior full gate was 410 PASS plus the reported coverage gaps,
M3t-3 full-suite dependency and known netcheck flake. Those are prior-HEAD
measurements, not measurements of this diff. No commit, kernel/image build or
VM execution is part of U5. The supplied upstream checkout remains read-only.

## Upstream audit

Audited `git log` and production diffs for
`5638dda8f4d7ba3f9c1affb79a03bbd87231f2de..b65b96973cc8cf2815855820b9f1129f106209de`,
plus the changed decision-13/14 documentation and `fault_path.rs` tests.
The range contains exactly two commits:

| Commit | Consequence | Caller adaptation |
|---|---|---|
| `d5ab56c` (xj-obx.8) | VM split-store policy defaults off. Enabled compiled stores preflight crossing destinations with same-value one-byte atomic write probes before transferring data. x86 scalar transfers under16bytes retain native handling; wider x86 stores and applicable arm64 transfers get probes. Host backing offset, not guest page offset, determines crossing. Proven alignment can eliminate probes. | Enable `set_precise_split_stores(true)` during identity-VM configuration, before execution or compilation. CONFIG bit1 and M3 POLICY report the getter, rather than a requested flag. |
| `d5ab56c` | New backend `materialize_with_split_stores` and region counterpart. Default implementations interpret when precision is requested; old materialize methods still default to false. `TierUpRequest` snapshots the bool. | Forward both methods through `SharedBackend`, retaining compilation and C1 background-request forwarding. Test-only region adapter forwards the same policy and MXCSR. Regression checks compiled fault paths through wrappers. |
| `d5ab56c` | Policy changes invalidate code, links and pending publications; forks inherit it. Supported single-destination probe/map-check failures report no RAM changes. Actual-transfer faults after concurrent revocation can still be `PossiblyPartial`. REP/helper progress policies remain separate. Probes can trigger host dirty/COW effects without changing bytes. | Do not turn this into a blanket atomicity or exact-effect claim. Keep native calibration, transfer direction and exact memory predicates. Remove acceptance of the compiled split-store partial-commit divergence; split-store and retry must satisfy the authored predicates. |
| `b65b969` (xj-ir6.18) | Owned non-exhaustive `FaultPath` distinguishes Interpreter, CompiledBlock, Region, Helper with family/caller, LifterFetch, and Unknown. Immutable code maps retain compiled unit kind and region entry RIP. | Match all known variants explicitly; unknown/future variants emit no proof. Recheck host PC/instruction identity with `lookup_fault_info`, and exact transfer sites with `lookup_trap`. Transport these facts separately from raw-host provenance. |
| `b65b969` | Checked compiled exits identify a code-map function/instruction, with no exact transfer site. Host landing exits can carry exact transfer sites. A DIV memory-operand failure is distinct from its arithmetic helper; alignment checks precede helpers. Legacy recovery/custom exits may be Unknown. | Never invent a transfer site from a function entry or infer helpers from opcodes/requested profiles. Authored exact memory cells require a transfer site; UD2 checked exits can use compiled instruction identity. X87 and REP cells additionally require the correct family and caller. |
| `b65b969` | `test_support_force_region(entry, caps, mxcsr)` needs exclusive VM access and rejects lift/compile fallback or stale publication. It overrides ordinary hotness, even for single-block/non-loop fixtures; normal invalidation still applies. | Call it only for the M3 region profile before sharing the VM. Later dynamic fixture blocks use the test-only adapter's real single-block region compilation, so cache invalidation does not restore block compilation. Require actual Region metadata, never the request/counter. |

No changed production source outside core fault/code-map/VM/JIT ABI and
Cranelift code generation/backend was present. Exit variants, guest paging
policy and raw host-fault projection did not acquire new architectural facts.
Existing retained `ExitRequest::request_exit` async-signal-safety remains
explicit: one lock-free atomic RMW; no cloning/dropping in the callback. The
literal build confirmation was advanced after inspecting that implementation.
No Sony kernel/binary/disassembly was consulted.

## Local diff and wire evidence

The pin and ignored local dependency link now select the supplied clean checkout.
The XI guest context and startup layouts are unchanged. M3-only report kinds
18/19 carry path descriptor, host code-map key, region entry/fetch-denied byte,
instruction RIP, exact transfer RIP and width. Descriptor values are
Interpreter1, Block2, Region3, Helper4, LifterFetch5; helper family occupies bits
8–15 and caller bits16–23. Families are X871, FxState2, String3, Divide4,
CompareExchangePair5; callers are Interpreter1, Block2, Region3. Unknown does
not generate a report. SITE precedes PATH, then POLICY20 and the owning EXIT13.
POLICY20 contains the getter and is required by M3t-2, whose tracer attaches
after startup CONFIG. These reports remain observation only and cannot consume
an admission/notification. K extends the existing witness gate, not a new
provider. ABI parity checks cover the new constants.

The M3 region flag is0x1000, combined with witness0x400 (profile5120). Interpreter
remains3072. Region excludes interpreter/C1/selftest and is never selected by
ordinary execution. Block/helper/fetch profiles select1024; metadata, not those
flags, decides what really executed. Per-cell effective profile selection keeps
helper/fetch-only legs' other exact cells on their required block path.

M3t-1 pairs every fault path with the next admission or fatal trap boundary and
its actual saved RIP. Exact/edit faults require metadata, even if old profile
rows exist. Code-map recovery and successful host-return accounting remain
independent. A valid LifterFetch for a requested compiled fetch cell is a
coverage gap, not proof of compiled execution. Nonfaulting block evidence uses
the existing interrupted compiled-PC lookup and successful owning async return;
the lookup exposes no region unit identity. Missing nonfaulting coverage stays
NOT EXERCISED; malformed evidence and state differences remain FAIL.

M3t-2 now schedules block legs alongside native/interpreter legs. A block
execution row requires an active target request/epoch, an interrupted code-map
PC and the successful matching async host return. The decoder rejects wrong
owners, tokens, epochs, tiers and policy values. Fault paths are separately
bound to the next same-thread engine snapshot; unrelated fault metadata cannot
satisfy a nonfaulting suspend request. Chain/region/helper profiles are selectable
for controlled tests but their nonfaulting obligations are not silently promoted.

## Cells promoted to required evidence

For both raw and public M3t-1 artifacts:

- All exact interpreter faults require real metadata, including X87/String helper
  caller identity and the fetch first-unavailable byte.
- Exact block/region `load`, `store`, `rmw`, `vector`, `split-store`, `retry`,
  `deadflags-load`, `deadflags-rmw` require code-map transfer sites. `x87-helper`
  and `rep-progress` require Helper/X87 or Helper/String with the respective
  Block/Region caller and region entry where applicable.
- `compiled-helper` requires X87 and String caller witnesses for its two cells;
  `lifter-fetch` requires the actual crossing-fetch witness. Other cells on those
  legs still have their original effective block requirements.
- `edit/state` requires checked compiled/interpreter path identity per UD2.
  Faulting nested/fatal/S28 cells can now obtain real path proof too; their
  state, delivery, native-calibration and fatal-boundary checks remain required.
- Split-store no-byte-commit and retry-once predicates are exact. No named
  compiled partial-commit exception remains in the current acceptance contract.

M3t-2 block requests are now exercised by the runner and require actual execution
proof when the target is interrupted inside compiled code. This is an obligation,
not a claim that a particular not-yet-run request has produced the witness.

## Remaining NOT EXERCISED obligations

No new live measurement was made. The following is the exact source-level gap
list; actual missing samples still produce per-capture NOT EXERCISED and never
PASS. Raw/public are distinct cells wherever both artifacts exist.

M3t-1:

- `exact/fetch-straddle` on block and region: the denied instruction fails during
  lifting, before a compiled unit executes. Interpreter and lifter-fetch are
  required and can be proven.
- `async/spin`: compile critical-section deferral on interpreter, block and
  region remains xj-ir6.19. The block interrupted-PC witness does not discharge
  deferral. Region additionally lacks a nonfaulting unit-identity witness.
- Nonfaulting compiled coverage without a fault or an actual interrupted
  compiled PC remains missing for the following cells, on block and region:
  `wait/eintr`, `wait/restart`, `wait/restart-edit`, `nested/same-ast`,
  `shadow/query`, `shadow/ignored-blocked`, `shadow/nodefer`,
  `shadow/action-mask`, `shadow/reset-dfl`, `coherence/rewrite`,
  `coherence/remap`, `coherence/reprotect`. A real captured interrupted PC may
  discharge block coverage; no cache count or successful return substitutes.
  The public pin has no API for successful-return path identity.

M3t-2:

- Chain, region and helper for every non-driver authored cell listed below,
  each raw/public, and the original `thread_suspend` core leg. FaultPath has no
  direct-link traversal witness and no successful-return region/helper identity.
- Block requests that stop inside Rust helpers or an already-entered native wait
  have no compiled code-map PC. In particular the `rep-progress`, `masked-read`
  and `sigsuspend-mask` legs cannot assume that every request has a block witness.
  Missing block witnesses remain explicitly NOT EXERCISED per request, including
  wait/helper requests in the original core leg. Running-boundary samples in
  `exact-es-clear`, `exact-es-set`, and `active-handler` require real witnesses.
- Compile-deferral remains xj-ir6.19. All existing controlled-driver cells and
  full-suite M3t-3 lifecycle blocking remain unchanged, as enumerated below.

Authored chain/region/helper cells (each with and without `_public`):

- `xlate_suspend_exact/exact-es-clear`.
- `xlate_suspend_exact/exact-es-set`.
- `xlate_suspend_rep/rep-progress`.
- `xlate_suspend_wait/masked-read`.
- `xlate_suspend_wait/sigsuspend-mask`.
- `xlate_suspend_wait/active-handler`.

Controlled-driver cells: `internal-target`, `lifecycle-driver`, and the runner's
following named scenarios (the runner has a separate `internal-target` row):

- `before-run`.
- `checkpoint-to-run`.
- `exit-consumption`.
- `fault-token-then-suspend`.
- `suspend-token-then-fault`.
- `signal-token-then-suspend`.
- `suspend-token-then-signal`.
- `entry-admission-race`.
- `final-return-race`.
- `early633-ECANCELED`.
- `requester-EINTR`.
- `owner-exit`.
- `target-exit`.
- `replacement-generation`.
- `registration-revoke-and-TID-reuse`.
- `SIGKILL`.
- `SIGSTOP-SIGKILL`.
- `actual-compile-guard`.
- `host-helper-normal-PC-return`.

The full original-suite acceptance remains BLOCKED by M3t-3 guest fork/exec/debugger.
Latency obligations (1000 accepted warm samples per available tier, cold/contention
separation and the documented calibrations) are not discharged by host tests.

## Validation and tracking

Commands and final counts are recorded below after verification. Host parser
fixtures are synthetic; Cargo's upstream tests execute authored instructions in
host child processes, not a console VM. No FreeBSD DTrace/compiler attachment,
production static runtime link or full gate was run. The initial broad
`test_xlate_trace.py` invocation discovered the local SDK and ran fixture-build
tests before it was interrupted; subsequent runs select only its build-free
`M3Integrity` class. No kernel/image build or VM ran.

Beads could not open the shared database: `bd prime`/`bd show op-xe1.26.18`
reported `openat LOCK: operation not permitted` (workspace gate also denied).
`bd doctor` says embedded mode is unsupported for its general check. No bead
was closed, no tracking database was replaced, and no remote sync was attempted.
The supervisor should append this audit/test result to op-xe1.26.18 after review.

Final checks:

- 237 selected host tests passed:128 focused M3/C1/path checks and109 additional
  build-free trace/lint/M2t-3 regressions.
- Cargo workspace:147 tests passed (9 c1gate,23 c1run,112 runtime,2 ABI and1
  C/Rust ABI parity probe). Upstream emits its existing runtime-symbol warnings.
- Pinned upstream:16 `fault_path` tests and3 `fault_landing_pad` split-store tests
  passed, including native host fault/retry children. `CARGO_TARGET_DIR` was kept
  inside this worktree, not the read-only pin checkout.
- Generated observer equality/source-order/provider lints, shell syntax and
  `git diff --check` passed. Upstream status stayed clean; HEAD stayed f4e790c6.

Exact test invocations (all offline for Cargo):

```sh
PYTHONPATH=tests/orbis python3 -m unittest test_fault_paths test_m3t1_fixtures test_m3t1_witnesses test_m3t2_fixtures test_m3t2_observer test_xlate_trace.M3Integrity test_c1
PYTHONPATH=tests/orbis python3 -m unittest test_xlate_trace.XlateTrace test_xlate_trace.XlateLints test_xlate_trace.M2t3Trace
RUSTC_WRAPPER= cargo test --manifest-path runtime/orbis-xlate/Cargo.toml --offline --locked --workspace
CARGO_TARGET_DIR="$PWD/runtime/orbis-xlate/target/upstream-u5" RUSTC_WRAPPER= cargo test --manifest-path "$HOME/src/unemu-org/x86jit-pins/b65b969/Cargo.toml" --offline --locked -p x86jit-tests --test fault_path
CARGO_TARGET_DIR="$PWD/runtime/orbis-xlate/target/upstream-u5" RUSTC_WRAPPER= cargo test --manifest-path "$HOME/src/unemu-org/x86jit-pins/b65b969/Cargo.toml" --offline --locked -p x86jit-tests --test fault_landing_pad split_store
```

Proposed architecture amendment for supervisor review: translated execution opts
into precise split-store preflight, preserving qualified concurrent-revocation
limits; execution-path coverage uses owned engine metadata and independently
paired interrupted compiled PCs. Region forcing remains exclusive to test
profiles. No files under `docs/architecture/` or `docs/adr/` were edited.
