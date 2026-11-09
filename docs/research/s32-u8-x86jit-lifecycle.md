# S32 packet U8: consuming shutdown and copying-fork reconstruction

2026-11-08, `spike/s32-m3t3`. Integrates the in-progress merge of
`spike/s32-m3t2-u6` and replaces packet R's unavailable adapter at x86jit
`5a04b74d3c7e798b5c3d4bc00a28093eaf6fe5df`. The pinned checkout was linked
read-only with `runtime/orbis-xlate/build.sh --link-only --x86jit`; its HEAD,
index and working tree were unchanged. No kernel/image build or VM run occurred.
Authority: private M3t-3 design and Q ledger sections 7, 8 and 13 (R/U).

## Merge resolution

The only conflict was `xlate/src/run.rs`. Retain R/E's `dispatch_owned`, scoped
engine leases, engine-free calls/checkpoints/trap retries, lifecycle service,
exec completion rules, process-owned mailboxes and event cursors. Integrate U5–U7's
VM-aware exit reports, precise-store policy report, fault path/provenance,
Interrupted path/chain/RIP and deferred-section witnesses inside the engine
scope, before another run. Incoming witness regression tests remain intact.
The pin, precise split stores, fault/interruption harness and deferral changes
outside this conflict remain in the merge.

## Upstream contract and runtime adaptation

The consuming API is documented in `x86jit-core/src/vm.rs` at the exact pin.
`Vm::shutdown(self)` cancels queued work, finishes in-flight work, joins workers,
discards completed products and destroys backend/cache/memory in order. Its
success report guarantees all started workers joined; zero is valid for lazy
workers never started. `ShutdownReport` carries workers joined, jobs cancelled
and outstanding resource handles. A live vCPU or compiler owner, or worker
panic, returns `ShutdownError` after joins. Diagnostic tokens are distinct from
resource owners. `SharedBackend` and `TestRegionBackend` keep their U7 shutdown
forwarding, including destruction of the concrete shared backend.

`Pinned5a04b74` calls this real API after transport handles, vCPUs, metrics and
external generation owners have been released by R's existing ordered drain.
Success requires zero outstanding handles. Runtime witness sites record all
three report counts before DISPOSED and ARM. Shutdown errors or an invalid
success report produce `XI_LIFECYCLE_SHUTDOWN` (`0x52310006`) through REPORT_EXIT
and native exit70; no ARM, host fork, rebuild or guest continuation follows.
The new diagnostic agrees in C/Rust and has a C probe. It does not reuse
`XI_LIFECYCLE_SHARED_VM` (`0x52310005`) or add a wire enum/operation.

All JIT backend factories install `set_worker_spawner` before submission.
The worker applies its FreeBSD signal mask and reads it back before entering
the compiler. It permits libthr's reserved SIGTHR and unmaskable KILL/STOP.
A setup failure joins the worker without running the task and returns a spawn
error through upstream's existing background fallback. The existing native
mask adapter otherwise virtualized writes, so U8 adds a narrow SIG_BLOCK path
for threads without a guest context. Registered guest dispatchers still use
virtualization; internal threads gain no native unmask/replacement capability.
Portable tests exercise setup ordering/failure and real worker joins; live
FreeBSD masking still needs the supervisor run.

`new_vcpu_with_source_id(id)` reserves the explicit identity but supplies
neither logical CPUID overrides nor TSC_AUX. Rebuild restores the full saved
CPUID overrides (including XCR0) and architectural state. The factory installs
a fresh reference CPUID table and `HostCpuSource`; its AUX mapping continues to
use `processor_slot(source_id)`. No old source Arc is restored. Every rebuilt
VM reapplies precise split stores and AMD x87 pointer policy through the common
configuration, including eager/region/background profiles.

Once creation is quiescent, disposal snapshots the actual `Vm::next_source_id`
cursor, including IDs consumed by failed, removed or unregistered vCPUs.
Surviving slots alone are insufficient. Both rebuilds seed the fresh VM with
`set_next_source_id` and explicitly construct surviving IDs below that cursor.
The child retains the parent's cursor even when only a secondary caller
survives. Further automatic allocations advance monotonically across repeated
resets. Rewind/duplicate/exhaustion errors remain failures, never ID rewriting.

## Required harness cells and evidence limits

Clear the xj-ir6.3 / xj-ir6.20 pin exemptions in fixture manifests and H.
Interpreter copying/reset legs now launch when supplied with the bound private
manifest, including exact continuation, resources, running/blocked/632-held
peers, secondary callers, signals, exec and the original full suite. Worker
shutdown/join, parent/child reconstruction and fresh thread identities after
repetition are required. Compiled/chain/region/helper/background cells and
controlled phase drivers also remain required.

This does not turn API availability into live acceptance. The rich runtime
causal REPORT bridge, actual execution/guard/worker evidence, host libthr and
jemalloc evidence and original wait/debugger causality remain missing producer
proof. H still returns NOT EXERCISED for missing evidence and FAIL for malformed
captures, assertions or cleanup failures. No interpreter or synthetic replay
substitutes for required compiled or FreeBSD evidence.

## Validation

- Cargo workspace tests, offline/locked: 175 passed, including 140 runtime tests.
  Ownership/transaction tests now use the real pinned adapter. Added real
  worker completion/panic, named shutdown failure before ARM/fork, repeated
  parent/secondary-child allocator/CPUID/AUX/policy restore and spawner checks.
- FreeBSD amd64 runtime `cargo check --offline --locked --target
  x86_64-unknown-freebsd -p orbis-xlate --lib`: passed with the exact pin and
  signal-safe-exit build gates. This is a typecheck, not a kernel/image build.
- Read-only upstream tests with a worktree-local CARGO_TARGET_DIR: four
  Cranelift shutdown tests and nine `x86jit-tests --test source_ids` tests passed.
- Python XI host checks: 29 passed, including production signal-mask adapter
  tests and FreeBSD header syntax probes.
- Python M3t-1/2/3, C1, fault/execution paths and runner regressions: 172 passed.
  This includes the new required interpreter-launch regression. The focused
  M3t-3 fixture/observer suite also passed all 25 tests.
- Python xlate host regressions (`test_xlate*.py`): 231 passed in 203 seconds.
- Formatting, shell syntax and diff whitespace checks passed.

Existing upstream libc symbol-signature warnings and authored fixture file-read
ResourceWarnings remain. Neither establishes a runtime failure.

Beads `prime`/search cannot open the shared database (`openat LOCK: operation
not permitted`); its skill is absent at both documented paths. No issue closure,
remote sync, commit, push or merge continuation is performed. `git add` was
attempted for the resolved file and U8 changes, but failed with:

```text
fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-m3t3/index.lock': Operation not permitted
```

The worktree file has no conflict markers; the unchanged index still lists
`run.rs` as unmerged. The supervisor must stage the resolved file and U8 changes
from a session that can write the shared Git index. The merge remains open.
