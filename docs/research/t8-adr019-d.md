# T8: ADR-019 step (d) - dependency intervals and one completion per host consumer (op-1y2.15.3)

Date: 2026-11-12. ADR: [ADR-019](../adr/ADR-019-gpu-resident-async-rendering.md), decision 9 step (d).
Chapter: [09 amendment 2026-11-12](../architecture/09-graphics.md).

## Question

Before step (d), the backend waited for the GPU at each dependency interval. Does it get faster
if it seals the intervals and completes all retained ones with a single submission and fence
wait, only when a host consumer needs the result? The answer must keep faithful mode
byte-identical.

## Change

- **Sealed intervals.** An interval keeps its command buffers, publication plans, private launch
  data and owners without being submitted.
- **One completion per host consumer.** A CPU read, a label, EOP or a flip completes every
  retained interval in one queue submission with one fence wait.
- **Fault gating through the prefix.** One status array gates each publication. An earlier fault
  suppresses all later publications; a later fault never suppresses an earlier good one.
  Cancelled intervals restore their private writes in reverse order. Recovery replays only the
  failing interval's valid prefix.
- **Wait attribution.** Every wait records its origin: call site, reason, interval ordinal, draw
  serial, host-read category and overlap class. `draw_batch` prints them as `wait_origins`.
- **Imported depth.** Imported D32/S8 and HTILE planes are admitted as GPU-side plane sources and
  take no CPU snapshot.
- **Allocation budget.** The budget counts device allocations by identity: imported images,
  conversion buffers and snapshot buffers. Sealed intervals are charged once, and active ones
  are accounted incrementally.

The change was first written on the pre-E1 backend, then ported onto E1 and the central read
barrier, then went through four review and fix rounds.

## GPU qualification on the Mac (MEASURED, round 4)

| Suite | Result |
|---|---|
| Public draws GPU tests | 139/139 |
| Private host-import differentials | 3/3 |
| Vulkan ignored GPU tests | 9/9 |
| Golden oracle | 52/52 |

The golden oracle's corpus was written by the unmodified base revision c41dbf05 and compared
with this change: faithful observables (labels, events, fault prefix, backing bytes) are
byte-identical.

## Live Celeste title (MEASURED)

All runs: x86jit 979ba53, 16 GiB arm64 guest under HVF, `OPGPU_PROFILE_SYNC=1`. Title execute is
the title context's backend execute time per displayed frame.

| Run | Guest kernel | Backend | fps | Title execute per frame (ms) |
|---|---|---|---|---|
| r87 / r103 | before early return | main before the barrier / with the barrier | 3.77 / 3.76 | 107 / 101 |
| r112 | before early return | main 9b3c9821 | 3.19 | 105 |
| r104 | before early return | step (d), pre-E1 | 4.51 | 83 |
| r110 | before early return | step (d) port, first round | 4.16 | 94 |
| r109 | early return (op-1y2.15.12) | step (d), pre-E1 | 8.53 | 90 |
| r115 | early return, round 2 | this change (round 4) | 9.15 | 78 |

Run r115 is the fastest Celeste run so far. Without the guest early return (op-1y2.15.12) the
guest catches up in fixed timesteps and the backend's gain shows only partly (r104, r110).

## Open review debt

The change merged under the merge rule in CLAUDE.md (owner decision 2026-11-12). Run r115 showed
two GPU errors that no earlier backend produced on the same title: a title shader memory fault
(op-1y2.15.15) and a compositor IB read as truncated PM4 (op-1y2.15.16). Review 4 left two
findings:

- resident-mode fault recovery can publish an older colour version (op-1y2.15.13; opt-in mode,
  shader-fault prefix only);
- checkpoint pruning does O(N³) work per submit (op-1y2.15.14).

All four are `review-debt` beads in the backend draw path. Their fix round started right after
the merge.

## Debt round 1 (2026-11-12)

The first debt round fixed three things:

- The resident fault-recovery colour order (op-1y2.15.13). Within one attachment, the newest
  committed version now wins.
- Checkpoint pruning (op-1y2.15.14). The cost is now O(1) amortized per draw and per barrier.
- A depth-suppression allocation leak, introduced and caught inside the round.

It also adds the opt-in fault dump `OPGPU_FAULT_DUMP=<dir>`. For each faulting submit the dump
holds:

- the IB chain as the backend read it, with its extent;
- the failing draw's state;
- the descriptors and resource ranges the draw consumed.

The harness refuses GPU byte captures on arm64, so this dump is the only way to capture such a
fault.

GPU qualification on the Mac (MEASURED):

| Suite | Result |
|---|---|
| Public draws GPU tests | 141/141 |
| Private host-import differentials | 3/3 |
| Vulkan ignored GPU tests | 9/9 |
| Golden oracle | 52/52 |

Live Celeste run r116 (MEASURED): guest early-return kernel round 2, this backend, fault dump
armed. Result: 10.78 fps steady (windows 10.0-10.9), title execute 68.5 ms per frame, zero GPU
errors.

The two r115 errors (op-1y2.15.15, op-1y2.15.16) did not recur in r116, and no dump was written.
They stay open until a dump captures them or later runs show they are gone.
