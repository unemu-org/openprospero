# T8: ADR-019 step (c) on the Mac (op-1y2.5)

Date: 2026-11-11. ADR: [ADR-019](../adr/ADR-019-gpu-resident-async-rendering.md), decision 9,
step (c) concurrent transport, tickets, asynchronous submission and the completion service.
Earlier steps: [t8-adr019-ab.md](t8-adr019-ab.md).

## Plan of the step

Step (c) lands in slices, each measured on its own:

- C0: the guest driver keeps several synchronous transfers outstanding across contexts, and the
  backend can trace each request's lifecycle (`OPGPU_PROFILE_LIFECYCLE`). Host execution stays
  serial.
- C1: one retained device heap per drawing context.
- Later slices: tickets and asynchronous submission with a completion service, then one execution
  lane per context.

Decisions recorded in op-1y2.5:

- Guest ioctls stay synchronous until the completion service lands.
- Each context has at most one unresolved fault-sensitive interval.
- Unknown aliases serialize conservatively.
- Unconfirmed completion or device loss stops the backend (fail-stop).
- A context waits behind its own pending flip.
- About 672 MiB of host memory for two context heaps is accepted.

## C1: retained device heap per context (op-1y2.5.1)

Before C1 the device kept one shared deferred heap (336 MiB). A switch to the other drawing
context re-uploaded that context's mirror into it. C1 keeps one heap per retained context, at
most two, and follows the host mirror's LRU. Uploaded identity is the context ID plus the
allocation generation. Destroy, UNMAP or ATTR loss of GPU authority removes the context's heap,
even while the context is inactive. Removed heaps retire through the queued-command and recovery
ownership path.

GPU qualification on the Mac: 98/98 public runtime GPU tests and 8/8 ignored Vulkan GPU tests
pass, including lifecycle and recovery differentials against the shared-heap arm.

Authored two-context benchmark (128 alternating pairs, six runs, MEASURED). Its fixture has
unknown generations, so the shared arm initializes the full mirror at every switch:

| Arm | Execute per run | Switch upload time | Switch clear bytes |
|---|---|---|---|
| Shared heap | 4.63–4.82 s | 4.12–4.16 s | 17.2 GB |
| Retained heaps | 0.16–0.23 s | about 1 ms | 0 |

Live Celeste title (16 GiB arm64 guest, x86jit `979ba53`, profile on), A = steps (a)+(b), B =
C1. Run r54 (B) did not boot: the guest panicked in `membarrier` (op-ddb.4, unrelated to C1).

| Run | Arm | fps | ctx 3 exec per frame (ms) | ctx 2 exec per frame (ms) |
|---|---|---|---|---|
| r52 | A | 3.20 | 124 | 73 |
| r53 | B | 3.00 | 123 | 141 |
| r55 | A | 3.43 | 123 | 66 |
| r56 | A | 2.88 | 128 | 149 |
| r57 | B | 3.41 | 120 | 69 |

In the live runs, B made no forced full uploads at switches. Switch upload work was about 5 µs
per title batch. The title's staging time fell from 7.2 to 5.9–6.0 ms per batch. The title's
mirror is host-imported, so the switches were already cheap before C1. The effect on the frame
rate is below the run-to-run noise.

The noise comes from the GnmCompositor (ctx 2), which has two modes. In one, a batch takes about
6.7 ms with 1 fence wait, and the title reaches 3.2–3.4 fps. In the other, a batch takes about
12.9 ms with 4 fence waits, and the title reaches 2.9–3.0 fps. Which mode a run takes is not
known yet (op-1y2.14).

C1 is kept because a later slice gives each context its own execution lane, and a lane needs its
own heap.
