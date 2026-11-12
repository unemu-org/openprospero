# T8: overlapping GPU execution with host preparation (op-1y2.15.19)

Date: 2026-11-12. ADR: [ADR-019](../adr/ADR-019-gpu-resident-async-rendering.md), decisions 1, 9 and 10.
Chapter: [09](../architecture/09-graphics.md), amendments of 2026-11-12.

## Starting point (MEASURED)

The run is r123: main with step (d) and F1b, the guest early-return kernel, and
`OPGPU_GPU_TIMESTAMPS=1`. A steady title frame is a `phase=draw_batch ctx=3 draws=22` line.

- Steady title frame: title GPU time 22.7 ms, of which 7.5 ms is raster draws. Compositor GPU
  time is about 4.9 ms per title frame.
- The GPU is busy about 32 ms of an ~80 ms median frame.
- The single execution worker records and submits work, then waits on a fence before it takes
  the next request. Host preparation and GPU execution therefore run one after the other, and
  the two contexts never overlap.
- The title is also suspended from the end of its submit until FLIP_DONE: about 5 ms of
  scheduling delay plus 10 ms of display wait per frame.

The design and its review are kept outside the repository, in the supervisor's notes. The work
is split into slices: T1, then S1 and S2 (eager submission of sealed intervals), then S3 (flip
overlap), S4 (per-context lanes, C4) and S5 (a v2 window with a completion service). The sections
below record each slice as it merges.

## T1: texture idle budget

Before T1 the idle texture cache was clamped at 512 MiB, against a title working set of about
933 MB. About seven images were evicted and recreated every steady title frame.

T1 derives the idle retention ceiling from the device: the minimum of a quarter of the
device-local heap budget and the recording budget. That gives 512 MiB at 2 GiB, 768 MiB at
3 GiB, and 1 GiB at 4 GiB or more; an unknown budget falls back to 768 MiB. Inside that ceiling
the cache keeps the measured working-set high water plus one maximum-size texture. The rule has
no per-title constant, and eviction under pressure is unchanged.

Validation:
- public draws GPU tests 141/141;
- golden oracle against c41dbf05: faithful mode byte-identical;
- the review found no P1 or P2 issues;
- full Mac gate PASS.

Live Celeste (MEASURED, early-return kernel, timestamps off):

| Run | Backend | fps | Title execute | GPU wait | Median frame |
|---|---|---|---|---|---|
| r128 / r130 | main with F1b | 12.02 / 11.85 | 56.4 / 57.5 ms | 28.8 / 29.4 ms | 69.2 / 70.2 ms |
| r137 | main with F1b + T1 | 12.85 | 50.1 ms | 29.1 ms | 67.4 ms |

## S1 and S2: owned in-flight intervals and eager submission

**S1.** Sealed dependency intervals become owned objects with the states Sealed, Recorded,
Submitted and Observed. The join keeps today's order:

1. observe all fences;
2. read the status once;
3. make one backward pass: restore the cancelled suffix in reverse, recover the failing
   interval, do the bookkeeping;
4. resolve the results forward in the runtime;
5. release labels and EOP.

Ownership is defined for every exit path: record failure, an error inside the backward pass, a
submit or fence error, a discarded draw or batch, submit end, reset and drop. Fallback and
recovery release the scratch buffers of each processed recording, and of an unsubmitted tail,
before they replay a prefix. Behaviour does not change.

**S2.** In faithful mode a sealed interval is submitted to the GPU as soon as it is sealed and
the queue has drained (`OPGPU_EAGER_SUBMIT=idle`, the default; `0` restores the old behaviour).
Every wait stays where it is, so GPU execution of interval N overlaps host preparation of
interval N+1. Three rules keep it correct:

- No interval crosses a submit boundary, and the submitted intervals are always a prefix.
- Pins are taken at submission time.
- `baseline_unchanged`, the one preparation read that could see bytes still being published,
  joins the in-flight subset through the existing blocked, unwind, join and retry path.

F1b's certified mirror selections never skip a refresh that a submitted interval's publication
requires.

Validation:

- Golden oracle against c41dbf05: byte-identical with `OPGPU_EAGER_SUBMIT=idle` and with `0`.
- Public draws GPU tests: 142/142.
- Vulkan ignored GPU tests: 9/9.
- Reviews: no P1 or P2 open.

Live Celeste, MEASURED. Guest early-return kernel; main f154d4e6 with F1b and T1, plus S1 and S2;
one pair of runs.

| Run | `OPGPU_EAGER_SUBMIT` | fps | Title execute | GPU wait | Median frame |
|---|---|---|---|---|---|
| r138 | 0 | 13.10 | 46.6 ms | 28.5 ms | 66.6 ms |
| r139 | idle | 15.38 | 39.3 ms | 18.7 ms | 50.9 ms |

The frame quantizes to the 60 Hz display tick. The title flips on a tick, so the frame period is
a multiple of 16.7 ms. S2 brings the title's execution plus the compositor's work before the
flip under 50 ms, so the typical frame drops from four ticks to three.

On the pre-F1b base the same change saved 7.5 ms of execute but only 1.5 ms of frame
(r133-r136): the saving did not cross a tick.

## S4a: device state split from lane state

S4a prepares per-context execution lanes (C4). It changes no behaviour.

- **Device.** One shared `Device` holds:
  - the Vulkan handles and queue mutex;
  - the pipeline, render-pass, texture, compute and import caches;
  - the buffer and descriptor reuse pools;
  - the recording-budget cap.
  Each of these sits behind its own lock.
- **Lane.** A `Lane` owns:
  - the CP state map, draw engine and checkpoint queue;
  - the batch with its sealed intervals and recordings;
  - the heap caches;
  - the context heaps (retention is per lane, so a lane never evicts another lane's heap);
  - the target scratch and the guest surface store.
- **Today.** One lane runs on the existing worker.

Validation: golden oracle against c41dbf05 byte-identical, public draws GPU tests 142/142, review
with no findings. Live r144 ran at 17.10 fps (median frame 50.8 ms), the same three-tick typical
frame as main.
