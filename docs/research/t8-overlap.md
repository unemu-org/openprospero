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
