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
- C5: flips and their display wait run on a display scheduler thread.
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

## C0: concurrent synchronous transfers (op-1y2.5.2)

C0 ports the reviewed concurrency steps 1–2 (lifecycle tracing and concurrent synchronous
transfers in the guest driver) onto the step (a)/(b)/C1 backend. Host execution stays serial, so
C0 is not expected to raise the frame rate. It removes the guest-side serialization that later
slices need.

Live trace (run r58, arm64 guest with the C0 `opgpu.ko`/`orbis.ko`, `OPGPU_PROFILE_LIFECYCLE=1`,
MEASURED): Celeste ran for 9 minutes with 633,816 lifecycle events. At most 16 requests from
2 contexts were outstanding in the backend at once. No two executions overlapped, and every flip
that reached the backend completed. Tracing itself lowered the frame rate (2.54 fps), so this run
is not used for comparison.

Paired live runs without tracing (A = integration image without C0 and backend C1, B = image with
the C0 driver and backend C0; both x86jit `979ba53` with the membarrier patch, 16 GiB, profile on):

| Pair | A fps | B fps | B/A |
|---|---|---|---|
| r61 / r62 | 2.30 | 1.73 | 0.75 |
| r64 / r63 | 2.67 | 3.11 | 1.16 |
| r65 / r66 | 2.35 | 2.55 | 1.09 |

The median ratio is about 1. The spread comes from the compositor's two modes, which give 74 to
166 ms of ctx 2 work per title frame in these runs. The title's own work was 119–146 ms per frame
in both arms. Runs r61 and r62 overlapped light host test jobs. C0 shows no regression beyond this
noise. The full gate passed.

## C5: flips and their display wait off the execution worker (op-1y2.5.3)

Before C5 each live FLIP held the single execution worker until the next display deadline, about
11–12 ms per title frame. C5 moves that wait, the label rotation stores and `FLIP_DONE` to a
display scheduler thread. The flipping context waits behind its pending flip; other contexts run.
GPU qualification on the Mac: all public draw tests pass (the public suite ran in 10 s instead of
about 70 s, because flips in the tests no longer wait on the worker).

Paired live runs (image m9a-dev-16 with the C0 driver, x86jit `979ba53` with the membarrier
patch, 16 GiB, profile on; A = main backend with the larger scratch pool, B = C5), MEASURED:

| Pair | A fps | B fps | ctx 2 exec per frame A / B (ms) |
|---|---|---|---|
| r87 / r88 | 3.77 | 3.72 | 60 / 63 |
| r90 / r89 | 3.58 | 2.98 | 67 / 96 |
| r91 / r92 | 3.47 | 3.58 | 71 / 68 |

The median is 3.58 fps in both arms. The flip time on the worker fell from 11–12 ms per frame to
0, but the frame time stayed at 265–335 ms. The flip wait therefore was not on the critical path.
Run r89 is slower because of the compositor's per-frame cost (96 ms), the known run-to-run noise.

C5 is kept because direct scanout (step (e)) and per-context lanes (C4) need a display scheduler
off the execution worker.
