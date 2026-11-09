# S32 M3t-3 packet R: runtime ownership and reset

2026-11-08 update: [packet U8](s32-u8-x86jit-lifecycle.md) integrates pin
`5a04b74`'s real shutdown, worker spawner and source identity APIs. It supersedes
the unavailable-adapter gate described below; the original packet's historical
validation and live-evidence limits remain distinct.

2026-11-07. Prototype implementation on `spike/s32-m3t3-r`, based on packet A
commit `4b0737ca`. Authority is the complete private M3t-3 design and frozen Q
ledger, with the owner's C1–C7 resolutions. This note contains no retail content.

Copying execution remains gated at x86jit
`5638dda8f4d7ba3f9c1affb79a03bbd87231f2de`. This packet does not claim live
copying-fork acceptance. No kernel/runtime build or VM was run; portable Cargo
unit tests compile and execute the host implementation and authored engine tests.

## Changes

`run::dispatch_owned` scopes VM/vCPU access around engine work. Guest calls,
CHECKPOINT, thread preparation, guest trap admission and lifecycle service run
after that scope returns. The legacy borrowed `dispatch` remains for portable
non-copying embedders/tests; production uses process inventory access.

`lifecycle::Process` owns the VM generation, fetch tracker, optional metrics,
all vCPUs, context/registration/transport allocations, continuations, dispatcher
phases and admission cursors. Host dispatch stacks retain a process reference
and scalar slot ID. Retained callback handles also belong to these enumerable
process slots. Disposal clears them before dropping vCPUs. Thread preparation
is counted until adoption cleanup/detach/join has finished. Child cleanup drops
absent project rows without joining copied pthreads or modifying sibling TLS.
The initial allocation used for placement checks belongs to its slot as well.

A returning guest operation publishes to its stable process-owned XI context
and records completion readiness without reacquiring the engine. Reset does not
replay, interrupt, or wait for that operation. Import follows reconstruction and
gate release. Non-last431 returns before trying to obtain another engine scope.
CHECKPOINT EINTR services lifecycle before retry; CHECKPOINT remains observation
only. EBUSY trap admission preserves the exact uncommitted trap publication and
its process-owned dispatcher phase until service permits retry.

The schema-1 fieldwise CPU record preserves all public CpuState values, including
latent AMD x87 pointers/selectors/opcode, vector state, REP registers, MMIO retry
state, selectors, TLS, CPUID override values, logical source ID and random state.
It excludes CpuSource/CpuidTable owners; fresh process configuration rebuilds
those. Exhaustive destructuring makes a newly added upstream field a compile
failure. Restore does not call process FP initialization or new-thread seeding.

`lifecycle::transaction` implements canonical v5 requests, one native consume,
independent rebuild, and two-stage abort. ABORT errors are followed by durable
QUERY; FINISH_ROLLBACK follows parent recovery. Postcopy reconstruction failures
have distinct parent/child diagnostics and native exit70. Parent failure is never
converted into a fabricated guest fork errno. Native wait/SIGCHLD policy remains
kernel-owned, including explicitly requested auto-reap behavior.

Before calling linked libthr `fork()`, a host-operation gate closes inventory
access and drains operations, including mutex waiters and slot destruction.
No inventory lock is held across copying. Both host returns thaw this gate before
using runtime locks. Host cancellation stays disabled through FINISH/ROLLBACK.
The child repairs current TLS and uses fresh transport/context allocations; the
dispatcher switches to the new context before importing FINISH's child result.

## Adapter boundary and evidence limits

`lifecycle::adapter::RuntimeAdapter` requires availability of all of:

- consuming shutdown with a worker-join/drain report, before memory/cache disposal;
- reserving the source-ID allocator above every saved logical identity;
- creating a fresh vCPU with an explicit saved source ID and CPUID overrides.

`Pinned5638dda` refuses availability before BEGIN or engine disposal. Its missing
shutdown method cannot substitute ordinary Vm Drop. The native wiring and the
transaction implementation are present behind that gate. Replacing this adapter
requires the accepted upstream xj-ir6.3/xj-ir6.20 API and a pin audit; no upstream
source, pin or build patch is changed here. Tests use a clearly named interpreter
model adapter with no worker. That model is not upstream acceptance.

**NOT EXERCISED:** actual worker shutdown/join order, real compiler guards and
compiled reset paths, libthr/jemalloc atfork callbacks and renewed allocation/
pthread/compilation, copying in FreeBSD, original suspend cases, live latent-FP/
REP/TLS continuation, child native wait status and repeated live resource bounds.
These require the supervisor's integrated K/N/R/E/F/H/U/V matrix. Runtime probe
markers or interpreter model results cannot satisfy those cells.

## Integration

K/N must bind QUERY's current participant TID/generation and per-member
continuation IDs to this inventory. Native ACK helpers accept foreign ACTIVE_CALL
only for the saved original call; K verifies that entry. Held peers service their
own saved continuation. Native token/build freeze remains K/N authority; local
transport depth alone is not its proof. Reconcile these helpers with the final
combined K/N production-adapter tests before enabling the gate. Preserve existing
parent registration generations and immutable632/634 ownership.

E's terminal exec adapter belongs after the engine scope in `dispatch_owned`.
It must retain terminal kernel progress and bypass old-image import/coherence on
replacement. A successful exec does not call the copying transaction's FINISH.
This packet leaves guest59 forwarding to E's integration.

H can probe `orbis_xlate_m3t3_runtime(stage, generation, slot, detail)` in
`lifecycle/witness.rs`. Stage constants describe snapshots, lease release,
pre-call save, mailbox readiness/import, disposal/rebuild and the copy window.
RUN_RETURN records the actual return from vCPU run; generation/slot zero there
are joined by host thread identity. All values are runtime identities/counts or
syscall numbers, with no guest PC/data. These sites do not prove native wait
enrollment, an actual compiler guard or upstream worker disposal by themselves.

## Validation and tracking

Portable `cargo test --offline --manifest-path runtime/orbis-xlate/Cargo.toml
-p orbis-xlate --lib`: **121 passed**. This also typechecks native transport and
thread orchestration in the host test configuration; the FreeBSD-only entry
factory was not cross-built. Existing upstream libc symbol-signature warnings
remain in the pinned dependency.

Python **3.14.7**, first on PATH: `test_xi_*.py`: **20 passed**.
`test_xlate_*.py`: **230 passed** (211 seconds). Existing Python resource
warnings concern authored-fixture file reads in `dynlib_oracle.py`.
`git diff --check` passes.

Beads skill was absent at the specified project/global paths. `bd prime` and
`bd ready` could not open the local database: `openat LOCK: operation not
permitted`. No claim, issue ID, closure, sync, commit, push or merge is asserted.
The supervisor must attach this delivery to existing packet tracking.
