# S35: GPU out-of-memory in Little Nightmares run ln27

Date: 2026-12-09. Branch `fix/s35-ln27-oom`, based on `main` 19522353. Bead op-1y2.22.

## What happened

Run `s35-ln27` (board, read-only) ran main 19522353 plus branch `port/s35-exec-reads`. Compared
with `s35-ln26`, it adds W3 killed-quad reads (1309cef3), PS POS_Z/POS_W inputs (19522353) and
the exec-reads branch. ln26 refused the draws these changes admit: its last summary counts 501 W3
refusals, 305 POS_Z/POS_W refusals and 88 `skipped_graphics_exec_read` refusals. So in ln27 the
UE4 GBuffer pass runs many more textured draws than before.

These lines come from `opgpu-backend.log` of ln27:

- Line 2772 (around t=127 s) is the last `phase=memory_budget` line: import_windows=67,
  import_bytes 4.50 GB, usage 6.22 GB, free 4.41 GB, idle 0.21 GB, protected 0.16 GB,
  scale_ppm full. The plan sums `budget - usage` per heap. RADV gives 2/3 of the total free
  space to the device-local heap. So the real headroom was about 6.6 GB of a 12.8 GB total.
- Lines 4617-4618: ctx 3 submit 916, 28 draws, execute 257 ms, result ok. This is the last
  submit line of any context. The ctx 2 flip loop, which ran every 17 ms before, also stops.
- Line 4630 is the last line: `radv/amdgpu: Not enough memory for command submission.` Before
  it, the vhost thread served about 3500 more requests. Submit 917 never logs a result.

The plan logs a line when the import set changes or when the scale moves by 1/16. No line
followed 2772, so the end-of-submit samples up to submit 916 still showed at least about 3.3 GB
free. That headroom was used up inside submit 917.

### ln26 at the same point

In ln26 the same ctx 3 sequence has the same shape. Submit 885 (28 draws, 266 ms) is followed by
submit 886, which has 107 draws and takes 10.7 s (line 4490). Then come submits 895 and 899, with
180 draws each, taking 19.4 s and 23.2 s.

The memory plan samples just before the submit-end texture trim. The lines alternate:

| ln26 line | After | usage | idle (evictable) | protected textures | scale |
| --- | --- | --- | --- | --- | --- |
| 4578 | 180-draw submit 895 | 7.94 GB | 0.22 GB | 1.04 GB | 0.881 |
| 4588 | submit 898 | 6.04 GB | 0.97 GB | 1.03 GB | full |
| 4599 | 180-draw submit 899 | 7.94 GB | 0.22 GB | 1.03 GB | full→0.881 |

So in ln26 a long GBuffer submit already holds about 1.9 GB more than the plan's steady state
until the submit ends. ln27 submit 917 is the counterpart of ln26 submit 886. It runs the draws
that ln26 refused, and it grew past the device's capacity.

## What failed

`radv/amdgpu: Not enough memory for command submission.` is RADV's message when the kernel CS
ioctl returns `-ENOMEM`. The allocations themselves succeeded; the submission failed. The device
enables `bufferDeviceAddress` (`graphics/vulkan/src/lib.rs:820`), so RADV puts every BO of the
device on every submission's BO list. That includes the 67 imported windows (4.5 GB). The kernel
must make the whole list resident in GTT and the VRAM carve-out (12 GiB `ttm.pages_limit` and
the carve-out; the RADV heaps add up to 13.4 GB). An allocation can succeed by evicting other
BOs to system memory. A submit fails once the device's total no longer fits.

The other candidates do not match the evidence:

- **VRAM carve-out.** It is not the limit on its own: VRAM BOs fall back to GTT.
- **One huge buffer.** Every native texture, chain or snapshot is bounded by
  `MAX_NATIVE_TEXTURE_BYTES` (64 MiB).
- **BO count.** The BO list is the global list either way.
- **Imports.** No import window was added after line 2772.

The `queue_submit` error goes through `fatal_in_flight` (`_exit(70)`), which by design writes no
diagnostic. That explains why nothing follows line 4630.

## Where the memory goes: textures are trimmed only at submit end

1. `Vk::end_submit` (`graphics/vulkan/src/lib.rs`) is the only place the sampled-image cache
   is trimmed (`Textures::evict_idle`), and it runs once per guest submit. Recording admission
   (`recording_budget_accepts`) bounds the bytes of one recording interval, and the memory plan
   reserves one interval (`reserve = recording limit + margin`). But the versions an interval
   used stay in `Textures::images` after it completes, until the submit ends. ln26 has a sync
   point for every draw (`sync_points=4841` = `executed=4841`). Each draw is its own interval,
   so recording admission never even fires. Nothing bounds the cache inside a submit.
2. Every image costs its device image plus its staging buffer (`Image::retained_bytes`, both
   allocated on the miss path in `texture_descriptors`). An anisotropic plain chain (a3882a95) is
   converted to RGBA32F, which is 4× the bytes of an RGBA8 source.
3. A likely amplifier, not proven by ln27's logs (no `OPGPU_PROFILE_SYNC` counters): the
   runtime snapshot cache (`graphics/runtime/src/native_textures_host.rs`, `get_packed_as`)
   keeps at most 128 MiB of raw plus converted pixels. That is one to four expanded chains. When
   a draw sequence samples more chains than that, entries are evicted and converted again. A
   re-created `TextureData` gets a new `allocation` (`entry.as_ref().map_or(id, ...)` with the
   entry gone). The Vulkan cache reuses an idle image only for the same allocation, so each
   reconversion allocates a new image and staging buffer. The superseded version stays in the
   cache until the submit ends. The 10-25 s execute times of ln26's GBuffer submits fit repeated
   CPU detile and expansion.

## Fix

`graphics/vulkan/src/texture.rs`:

- `Textures::created_since_trim` counts the image and staging bytes of new images. The count is
  charged on the miss path just before allocation: `bound_texture_growth`, in both the CPU/GPU
  upload branch and the native branch. `evict_idle` resets it at every submit end.
- When a submit has created `WITHIN_SUBMIT_TRIM_BYTES` (256 MiB, 4 × `MAX_NATIVE_TEXTURE_BYTES`),
  `evict_idle_within_submit` runs the submit-end trim policy at once. It uses the same limit
  (`texture_idle_limit_for(working set)`, which the live memory scale lowers), the same budget
  (`ImageBudget::idle_bytes`) and the same LRU order. It destroys only versions that the cache
  owns alone (`Arc` count 1: no queued, sealed, recovery or in-flight draw holds them) and whose
  upload completed (`ready`). Conversion resources and the submit-end gauges stay with
  `evict_idle`.
- Each such trim prints one line: `opgpu: phase=texture_trim_within_submit created_bytes images
  cached_bytes referenced_bytes idle_bytes idle_budget_bytes evicted evicted_retained_bytes
  trims_total`. `TextureStats` gains `image_within_submit_trims` and
  `image_within_submit_evictions`.

With the fix, texture memory inside a submit is bounded by these three parts:

- the versions that prepared draws hold (bounded by recording admission);
- the idle budget (at most `texture_idle_base`, 1 GiB, scaled by the live plan);
- 256 MiB of new images and their staging buffers between trims (GPU-converted tiled textures
  also allocate linear and lookup buffers that are not charged, so device bytes between trims can
  reach about 1.5-2x that; review 1 N1).

Before the fix, the bound was everything the submit ever created.

Cost: one add and one compare per image creation, never on a hit. A submit that creates less than
256 MiB never scans the cache. In the Celeste A/B log `ab2/main1.log` (13488 submits), the usual
submit creates 0-2 images. At most 12 are created in one submit, during loading, with the whole
cache at 0.49 GB. So at most a loading submit can reach the threshold, and then its trim finds the
idle bytes inside the budget (the working set there is 0.93 GB). Celeste's output cannot change in
any case. Eviction only decides whether an unchanged version is uploaded again. No SPIR-V,
pipeline key, planner record or descriptor content is touched, so the S35 ln14 byte-identity
audit (shader outputs) is unchanged by construction.

## Not changed (follow-ups)

- **Runtime snapshot cache thrash.** Converted chains could keep their `allocation` across
  snapshot eviction, so that the Vulkan cache updates the idle image in place. The 128 MiB bound
  could also count converted chains separately. Either one removes the reconversion CPU cost,
  which is the 10-25 s GBuffer submits. That is a performance change and needs its own review.
- **Diagnostics for the next run.** Run it with `OPGPU_PROFILE_SYNC=1`. Then each submit's
  `phase=textures` line shows the runtime snapshot cache's `evictions`, `detiles` and
  `converted_bytes`, and `phase=resource_drain` lines appear. Together with the new trim line,
  this tells thrash apart from many distinct textures. If the run still fails with few or no
  `texture_trim_within_submit` lines, textures are not the cause. The next candidates are
  attachment images and the colour/depth pools, which are also trimmed only at submit end.

## Validation (Mac)

`RUSTFLAGS='-C link-arg=-fuse-ld=lld' CC=/usr/bin/false CXX=/usr/bin/false cargo test --lib
--tests`, in the crate directories:

- `graphics/vulkan`: 277 passed, 19 ignored. New host tests (fake device):
  - `within_submit_trim_evicts_only_ready_cache_owned_versions_in_lru_order`: budget, LRU order,
    held and unfinished versions kept, gauges untouched, counter reset by `evict_idle`;
  - `misses_trim_inside_a_submit_only_past_the_creation_threshold`: no trim and no eviction
    below the threshold; trim before the allocation attempt once the threshold is crossed.
- MoltenVK GPU tests (`--ignored`): `texture::tests::abandoned_import_conversion_releases_windows_on_the_device`,
  `memory_budget::tests::live_device_reports_its_budget_and_keeps_static_caps_when_unconstrained`
  and `tiling::conversion_tests::gpu_native_expansion_matches_software_component_bits` pass. The
  three `pooling_gpu_tests` fail the same way on untouched main 19522353 (pre-existing).
- `graphics/runtime`: library 604 passed, 38 ignored, 1 failed; 20 integration suites pass (`draws`
  161 passed, 203 ignored). The failure, `vhost::tests::profile_sync_logs_rejections_once`, fails
  the same way on untouched main 19522353 (pre-existing).
