# op-xe1.17: exact filtering and steady-state submit cost

2026-10-27. Worktree `openprospero-perf`, branch `t5/perf-wait`, base `0ad5057`.
Uncommitted implementation; no bead was closed. Captures and shader exports remain
under `/private/tmp`. No firmware material is included here.

## Scope and evidence boundary

The supervisor measured a live regression from 5.8 to 2.1 UI fps between
`389fa51` and `0ad5057`. On the reported 24-draw submit, fence wait increased
34,899 -> 221,401 us, tiling 37,366 -> 58,221 us, refresh 24,990 -> 49,579 us,
and total execution 137 -> 396 ms. These are supervisor measurements, not local
results. `wait_us` measures CPU fence-wait wall time, including GPU transfers,
scheduling and driver effects; it is not a timestamp-query GPU measurement.

Local Metal execution is unavailable. Both the baseline and modified replay
attempts fail at Vulkan instance creation (`ERROR_INCOMPATIBLE_DRIVER`). Explicitly
selecting the installed MoltenVK ICD confirms that Metal is unavailable on this
device. GPU nanoseconds, GPU bit-identity, image reuse on the driver, replay
throughput and the resulting live UI fps remain unmeasured here. The commands
below provide those gates. Do not interpret the CPU results as a recovered UI fps.

## Causes addressed

* The exact native path previously did four integer vector fetches per 2D linear
  site, sixteen component conversions and twelve generic software lerps. A hot
  captured fragment module has 21 sample sites. For UNORM/SNORM this repeated the
  exact quotient per fetched component, per pixel, per site. Generic float
  filtering included exceptional-value/FTZ handling even for normalized inputs.
* Every changed CPU snapshot got a new immutable version ID and consequently a
  new VkImage/staging allocation. The supervisor's 6,038 image creations exceed
  3,497 detiles: content versioning alone cannot account for all creations.
  Cache eviction also recreated unchanged CPU versions. The previous GPU cache
  discarded all idle images when over budget; the CPU cache cleared every entry.
* A single changed byte previously caused full detiling and uploading. A
  1920x1080 RGBA8 source is 8,294,400 visible bytes. The reported 12.5 GB across
  3,497 detiles averages roughly 3.6 MB per detile. That counter summed complete
  expanded snapshots, including repeated whole-image work, rather than changed
  source bytes. It cannot identify how many source bytes actually changed.
* Live `RamBacking` has no reliable external-write generation. It must compare
  bytes afresh; replay `PageImages` has exact generations and already skipped
  unchanged snapshots before this change. No guessed live generation was added.

The increased live tiling/refresh costs are **not causally resolved by those two
aggregate timings**. Whole-image reprocessing, cache churn and memory traffic
are demonstrated mechanisms. Unified-memory contention or changed texture update
frequency could contribute, but were not measured. CPU-only replay cannot isolate
GPU contention. New changed-block, checked-byte, converted-byte, generation-hit,
eviction, update and transfer counters make that distinction observable on the
next live run. Host tiling/refresh costs remain distinct from GPU timestamp time.

## Implementation

The bounded native profile now stores the interpreter's exact FP32 conversion in
a float image. UNORM/SNORM tables use the interpreter's quotient, not Vulkan's
normalized conversion. Integer images retain raw UINT storage and conversion.
Float specials retain their existing named software fallback.

Linear 2D sites use one `OpImageGather` per stored component (including additional
components when fixed-border semantics require them). Hardware supplies tap
addressing; software retains GFX7's 8-bit quantized weights and operation order.
Gather coordinates select the already-computed integer footprint, independently
of the quantized weights. Point and 1D sites retain explicit fetches.

Zero or finite converted components with magnitude in [2^-30, 2^30] select a
bounded filtering profile. Two axes of quantized interpolation cannot underflow
or overflow FP32 in this domain, including cancellation. Separate RTE operations
with `NoContraction`, endpoint selection and signed-zero repair replace the
full generic float unit. Other finite FP32 images remain native with the generic
lerp; profile changes participate in shader keys. Integer/NaN/denormal policies
are not relaxed.

CPU snapshots retain compact linear pixels. A fresh 4 KiB-block comparison marks
source runs; only changed visible runs are detiled and changed rows reconverted.
Padding-only changes preserve the old version. Immutable CPU versions remain
valid for prepared draws. `bytes_detiled` now counts source run bytes actually
copied; `converted_bytes` separately counts converted output rows, so these new
counters must not be directly equated with the old expanded-byte statistic.

VkImages and staging buffers are updated in place only when the cache owns the
sole reference to a completed version with the same logical surface, extent and
format. Prepared/in-flight draws retain old versions. Reused images transition
from GENERAL and transfer only coalesced changed rows; first uploads initialize
the full image. CPU and GPU eviction now remove oldest entries individually.
The CPU budget includes raw, compact linear and converted pixels.

Opt-in `OPGPU_GPU_TIMESTAMPS=1` records per-draw render-pass and complete batch
intervals. Queries are read after the existing fence, use queue valid-bit masking
and the device timestamp period, and add no fence waits. Draw profiling isolates
preceding copies with an execution barrier, so measure throughput separately
without timestamps. Unsupported timestamp queues produce an explicit error.
The live draw-batch summary includes `gpu_draw_ns` and `gpu_batch_ns`.

## Local measurements

Release CPU benchmark over the r10 `draw-textures-05.opgpdump` capture. Descriptor
and program discovery are outside the timer; each pass plans the capture's
native bindings over fixed backing bytes. Ten measured passes after a first
pass; medians below are individual local runs, not confidence intervals.

| CPU planning mode | Base 0ad5057 | Modified |
|---|---:|---:|
| Unchanged, tracked generations | 1.342 ms | 1.237 ms |
| Unchanged, untracked comparison | 6.073 ms | 5.345 ms |
| One changed byte in largest UNORM image | 5.594 ms | 4.425 ms |

In the sparse case, ten additional passes detiled **82,944,000** bytes before
and copied **80** source-run bytes after. Modified conversion processed
**307,200** output bytes: one 30,720-byte FP32 row per pass. The GPU reuse test
requires a one-texel update to upload one converted row; that driver assertion
still needs Metal execution.

The volatile benchmark checks **57,490,176 bytes per pass**. No changed bytes
means no additional detiles in either revision. CPU generation hits are not proof
of live vhost dirty tracking. Cold tracked planning increased **11.134 -> 22.355
ms** in this run: CPU float conversion and larger snapshots cost memory/time.
FP32 RGBA storage can expand an RGBA8 image fourfold; sparse updates amortize it,
but a workload rewriting entire images may pay this cost every submit. The GPU
benchmark must decide whether the fragment savings compensate on the Mac.

The existing private module audit exported the same 13 structural modules from
both revisions. Offline MoltenVKShaderConverter 1.4.2, MSL 3.0, default converter
options, without Metal compilation:

| Fragment module | Native sites in helper | Before MSL bytes | After MSL bytes |
|---|---:|---:|---:|
| 01 | 1 | 70,123 | 68,820 |
| 05 | 6 | 187,643 | 186,616 |
| 07 | 9 | 91,018 | 89,718 |
| 11 | 21 | 151,787 | 152,357 |
| 12 | 1 | 44,296 | 42,117 |

Total distinct MSL: **1,114,860 -> 1,109,621 bytes**. SPIR-V:
**1,349,028 -> 1,340,900 bytes**. Overall source size falls only 0.47%; the
21-site module grows slightly because explicit bounded arithmetic replaces
calls. Dynamic conversion/addressing/filter work is the intended saving, not a
large source-size reduction. Modules 07/11 change four `.read` sites to four
component `.gather` sites; module 12 changes four reads to one gather. These are
structural instruction sites in shared functions, not total dynamic reads.
Offline converter sizes are not the actual driver's MSL sizes/options; use the
existing profile tool with a fresh driver dump directory for that comparison.

Private metadata/logs: `/private/tmp/t5-perf-{before,final}-msl.json`,
`/private/tmp/t5-perf-{before,final}-audit.log`,
`/private/tmp/t5-perf-sparse-{before,after}.log`. Derived shader files remain in
`/private/tmp/t5-perf-{before,final}-spv`.

## Supervisor GPU commands

Use the supervisor's working Vulkan/Metal environment. Decode and restore pages
and seed state outside each timed interval. The benchmark preserves the device,
texture cache and pipelines, times the final complete submit, excludes its first
warmup pass, checks execution/faults/completion/refusals, and prints mean/median/
p95 ms per submit and submits per second. This is headless replay throughput,
not a display/scanout fps measurement; capture submit count need not equal frame
count. The r10 capture is not the supervisor's live 24-draw steady-state sample.
A complete capture of that exact submit can replace the path.

```sh
env -u OPGPU_GPU_TIMESTAMPS RUSTC_WRAPPER= \
  OPGPU_BENCH_DUMP=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs/draw-textures-05.opgpdump \
  OPGPU_BENCH_N=30 \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_steady_state_submit_benchmark -- --ignored --exact --nocapture
```

Timestamp run (separate from throughput measurement):

```sh
env RUSTC_WRAPPER= OPGPU_GPU_TIMESTAMPS=1 \
  OPGPU_BENCH_DUMP=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs/draw-textures-05.opgpdump \
  OPGPU_BENCH_N=3 \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_steady_state_submit_benchmark -- --ignored --exact --nocapture
```

For actual driver MSL sizes, use a fresh private directory and a separate run
(the conversion/performance logs also perturb throughput):

```sh
mkdir -p /private/tmp/t5-perf-after-driver-msl
env RUSTC_WRAPPER= \
  MVK_CONFIG_SHADER_DUMP_DIR=/private/tmp/t5-perf-after-driver-msl \
  MVK_CONFIG_PERFORMANCE_TRACKING=1 MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=2 \
  OPGPU_BENCH_DUMP=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs/draw-textures-05.opgpdump \
  OPGPU_BENCH_N=1 \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_steady_state_submit_benchmark -- --ignored --exact --nocapture \
  > /private/tmp/t5-perf-after-driver.log 2>&1
python3 tests/orbis/opgpu_pipeline_profile.py \
  /private/tmp/t5-perf-after-driver.log /private/tmp/t5-perf-after-driver-msl \
  > /private/tmp/t5-perf-after-driver.json
```

A private baseline source copy of `0ad5057`, with only the same benchmark and
timestamp instrumentation, is ready at `/private/tmp/t5-perf-baseline/graphics`.
Run these commands with
`--manifest-path /private/tmp/t5-perf-baseline/graphics/runtime/Cargo.toml` for
before numbers (use separate `before-driver` log/dump names for MSL). This copy is outside git and is not a new commit. Its
`images_updated` counter is instrumentation-only and always zero. The baseline
retains its original native filtering, snapshots and image cache.

The new pre-quantization bit checks and existing hybrid GPU suite:

```sh
env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/runtime/Cargo.toml --test draws hybrid_ \
  -- --ignored --nocapture

env RUSTC_WRAPPER= \
  OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --nocapture

env RUSTC_WRAPPER= \
  OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r11_gpu_predecessors_complete_before_damaged_submit_534 \
  -- --ignored --exact --nocapture
```

`hybrid_filter_matches_interpreter_bits` compares all four sampled channels via
XOR with interpreter-expected FP32 bits, before BGRA8 conversion. It covers
UNORM/SNORM8/16, half/float, both weight roundings, wrap/mirror/edge/border and
signed zero. Existing native/software equality assertions remain exact.

## Validation and remaining gate

Local CPU suites cover SPIR-V validation (including all new bit-check modules),
generation/alias invalidation, immutable snapshots, partial detiling against full
and scalar-address oracles across layouts/slices/crops, and sparse upload-region
coalescing. Runtime, Vulkan and tiling suites pass. GPU-dependent SPIR-V buffer
format tests stop at device creation here; CPU SPIR-V unit tests run separately.
The Vulkan suite also exposed a pre-existing null slice with zero stage count
in pipeline diagnostics; the slice is now formed only for nonempty stages.

A final acceptance claim requires the supervisor's GPU bit gates, baseline/after
draw and batch timestamps, measured replay throughput and a comparable live
24-draw submit. Refresh/tiling contention remains a hypothesis until those
measurements. No recovered live UI fps is claimed.

Beads access is blocked by sandbox permissions on the shared Dolt LOCK and
`.beads.gate.lock` outside this worktree. `bd prime` and `bd show op-xe1.17`
reported this; no claim/update/close/sync was performed. The supervisor can append
these findings to op-xe1.17 and keep it open pending the GPU gates.
