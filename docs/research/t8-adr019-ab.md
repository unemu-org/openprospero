# T8: ADR-019 steps (a) and (b) on the Mac (op-1y2.15.1, op-1y2.15.2)

Date: 2026-11-11. ADR: [ADR-019](../adr/ADR-019-gpu-resident-async-rendering.md), decision 9,
steps (a) heaps, descriptor pooling and preparation caching, and (b) D32/S8/HTILE on the GPU.
Chapter: [09 amendment 2026-11-11](../architecture/09-graphics.md). Capture format:
`graphics/protocol/SPEC.md`, "Streamed context windows".

## Question

ADR-019 orders the GPU backend work so that each step can be measured on its own. Steps (a)
and (b) keep the synchronous transport and the faithful contract. Do they lower the CPU time
per Celeste title frame, and by how much does the frame rate move?

## Method

- Host: Mac, M5 Pro (18 cores), MoltenVK. Guest: S32 arm64 FreeBSD under HVF, 8 GiB, Celeste
  (CUSA11302) at its title screen, translated by x86jit. One VM at a time.
- Live pairs: the same guest image and launch, only the `opgpu` backend binary differs.
  Arms alternate order. `OPGPU_PROFILE_SYNC=1` in both arms, so absolute fps are lower than
  unprofiled runs. Each run reports fps over the last 300 s ending at the title's last flip
  (ctx 3), and per-frame execute time of ctx 3 (the title) and ctx 2 (GnmCompositor).
- Offline replay: the S33 capture of the title's ctx 3 window, streamed format, six runs per
  arm (`private_ordered_submit_benchmark`). Replay has no compositor and cannot show
  cross-context effects.
- Prep buckets: `draw_batch` lines carry `prep_*` buckets and a signed `other_rest_us`;
  `sum(prep_*) + other_rest_us == other_us` held exactly on all 14,951 batches of the
  attribution run.

## Attribution before step (a) (MEASURED, run r30, ctx 3, 377 steady batches of 22 draws)

Per batch: execute 197 ms. Of the 102 ms `other_us`: draw 32, attachment 17, device 16,
publication 11, run rest 9, alloc 6, descriptor 5. Also wait 41, tiling 20, refresh 18.
Per batch the backend made 60 buffer allocations (335 MB) and 8.5 descriptor pools. Shader
translation, pipelines, heaps and mirror freshness were already cheap (all hits, mirror
pieces host-imported with 0 compares).

## Step (a): pooled scratch buffers and descriptor pools

Change: buffers up to 64 MiB and descriptor pools return to bounded pools after their batch
completed or after valid-prefix recovery (128 MiB / 128 idle buffers, 2 s age; 128 idle
pools); an alias-plan cache (16 entries, 4096 ranges); cached host-import view length.

Live pairs, A = instrumentation only, B = pooling (MEASURED):

| Pair | A fps | B fps | B/A |
|---|---|---|---|
| r30 / r32 | 1.30 | 2.14 | 1.65 |
| r33 / r34 | 1.38 | 2.18 | 1.58 |
| r36 / r35 | 1.44 | 2.11 | 1.47 |
| r41 / r42 | 1.68 | 2.46 | 1.46 |

Median about 1.52x. ctx 3 execute per frame 296–348 ms (A) vs 200–221 ms (B); ctx 2 per
frame 195–340 vs 88–235 ms; compositor batch 21.9 → 7.2 ms (buffer allocations 30.4 → 0.5).
Run r37 (A) stalled before Celeste's first submit (op-xe1.26.12.4; it also happens without
pooling) and r40 (A) started late; both pairs were dropped.

Replay (ctx 3 only): B/A median 0.93 per drawing submit. Pooling pays mostly where contexts
interleave, which replay does not show.

## Step (b): D32/S8 tiling on the GPU and deferred HTILE draws

Change: (b1) D32 and S8 planes are tiled and detiled by compute on the GPU; (b2) HTILE draws
in accepted states join the batch, with GPU fills for clears and expansions and
materialization before every consumer (chapter 09 amendment). GPU qualification on the Mac:
96/96 public draw tests and 14/14 b1/b2 differential tests pass. That run also found a real
gap, fixed before merge: READ_TAGS over a metadata alias skipped colour publication of the
immediate path.

Live pairs on image m9a-dev-14, A = step (a), B = steps (a)+(b) (MEASURED):

| Pair | A fps | B fps | ctx 3 exec per frame A → B (ms) | ctx 2 exec per frame A → B (ms) |
|---|---|---|---|---|
| r44 / r45 | 1.96 | 1.99 | 216 → 141 | 215 → 263 |
| r47 / r46 | 1.91 | 2.15 | 217 → 130 | 222 → 244 |
| r48 / r49 | 2.19 | 3.02 | 199 → 130 | 115 → 134 |

Per active 22-draw ctx 3 batch: 220–236 → 136–169 ms (−33 to −40%); CPU tiling 31–34 ms → 0;
immediate draws 4 → 0; fence waits 24 → 15; wait 70 → 62–66 ms. Replay (ctx 3 only, six
pairs): 79.5 → 45 ms per drawing submit.

The title's own cost fell by about a third, but the frame rate moved less. The compositor
(ctx 2) issues 9,000–12,000 batches per 300 s at 7–15 ms each, about 0.4 s of backend time per
second, and that load varies between runs (115–263 ms per title frame). The two contexts
still run one after the other. This is op-1y2.14 (hidden composition) and step (c).

## Caveat: guest memory

In r46 (B) and r48 (A) the guest killed Celeste with "failed to reclaim memory" after the
measurement window had begun; their windows are 246 s and 277 s. The same happened in a later
8 GiB run (r50, after 2.5 minutes). An 8 GiB guest is therefore not enough for every run;
see the 2026-11-11 addendum in [s32-translator-memory.md](s32-translator-memory.md).

## Result

Steps (a) and (b) together cut the title's backend execute time per frame from about
340 ms to about 130 ms. The best run reached 3.02 fps with profiling on. The next limits are
the compositor's work and the serial execution of the two contexts (ADR-019 step (c)), then the
remaining fence waits (step (d)).

## Follow-up 2026-11-11: scratch pool sized for the title

Profile of a steady title batch (22 draws) on main after C0: 40 pool misses per batch, ~432 MB of
fresh scratch allocations, 10.9 ms `buffer_alloc_us` plus 5.9 ms `prep_alloc_us`. The step (a)
pool kept at most 128 MiB / 128 idle buffers of up to 64 MiB. The pool now keeps up to 1 GiB /
256 idle buffers of up to 256 MiB (896 MiB more retention at most), with the same reuse rules.

Live pairs (image with the C0 driver, x86jit `979ba53` + membarrier patch, 16 GiB, profile on;
A = main backend, B = larger pool), MEASURED:

| Pair | A fps | B fps | B/A |
|---|---|---|---|
| r73 / r74 | 3.31 | 3.53 | 1.07 |
| r76 / r75 | 3.02 | 3.78 | 1.25 |
| r77 / r78 | 3.25 | 3.58 | 1.10 |

In B the title batch has 0 pool misses and ~0.03 ms of allocation. Batch execute fell from 113 to
100 ms, and the title's work per frame from 111–117 to 96–102 ms. Median gain is about 10%.

## Ceiling without draws (2026-11-11)

Run r80 used the same image with `--opgpu-no-draw`, so the backend skipped draws. The translated
guest (x86jit `979ba53`, arm64 under HVF) flipped Celeste at **30.96 fps**: 32.3 ms per frame, of
which 9.6 ms is the flip's display wait (MEASURED). The Legion KVM guest without translation
reached about 50 flips/s in the same mode (S33 `cnd1`).

The guest, translator, kernel and transport therefore allow about 31 fps on the Mac today. With
draws the title runs at 3.5–3.8 fps. The whole remaining gap is in the GPU draw path: the
title's ~100 ms, the compositor's ~60–100 ms, and the serial waits between them. Per title batch,
18 fence waits take ~50–74 ms, and checking 127k mirror pieces takes ~16 ms (ADR-019 steps
(c), (d) and (f)). Translator speed and background services are not the limit at this frame rate.
