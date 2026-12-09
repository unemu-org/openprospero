# S35: texture reconversion thrash in Little Nightmares run ln29

Date: 2026-12-09. Branch `fix/s35-texture-thrash`, based on `main` 40d55cc7. Bead op-1y2.22.
s35-ln27-oom.md predicted this problem as a follow-up ("Runtime snapshot cache thrash").

## Symptom

Run `s35-ln29` (board, read-only) ran main 40d55cc7 plus `port/s35-exports` and
`port/s35-vcc-uniform`. From around ctx 3 submit 609 on, every UE4 GBuffer submit takes 25-28 s.
For submit 717, `execute_us` is 28723121. The `phase=textures` counters are cumulative over the
process. Their per-submit deltas are the same for every GBuffer submit from submit 621 on
(`opgpu-backend.log` line 30131 and later):

| Per GBuffer submit (about 281 draws) | Value |
| --- | --- |
| native sites / per-draw snapshot hits | 1614 / 589 |
| lookups that reach the snapshot cache | about 1025 |
| CPU `detiles` / `evictions` / `generation_hits` | 986 / 996 / 39 |
| `checked_bytes` (raw guest reads) | 2.53 GB |
| `converted_bytes` | 11.17 GB |
| Vulkan `image_misses` / `images_created` / `image_hits` | 963 / 963 / 17 |
| CPU `tiling_us` | about 12.5 s |

Totals at submit 717: 27357 detiles and 27176 evictions; 317.5 GB converted, 320.9 GB uploaded and
317.8 GB evicted on the Vulkan side.

## Diagnosis

### Which textures

The log has no per-texture line, so the shapes come from the within-submit trim lines
(`phase=texture_trim_within_submit`, 1999 lines). Each line reports the image and staging bytes
created since the previous trim. In 910 of the 1999 lines `created_bytes` is exactly
5 × 66,355,200 (+0 or +32 bytes). 66,355,200 = 2 × 33,177,600 = 2 × 1920 × 1080 × 16: one RGBA32F
1920x1080 image plus its staging buffer of the same size. A greedy split puts about 95% of all
created bytes (599 of 630 GB) in such pairs. So the converted textures are mostly **single-level
1920x1080 textures expanded to RGBA32F on the CPU** (`get_imported_inner`, the exact expanded
route). The anisotropic plain chains of a3882a95 are a minor part. A 1024x512 BGRA8 chain is
11.18 MB expanded, and the remainders of the trim lines fit only a few of them.

The 1080p shapes that pixel shaders sample, from `gpu-requirements.json` (static T# occurrences):
8_8_8_8 UNORM tile 14 (6860), 32 FLOAT linear (5926), 8_8 UNORM (2650), 16_16_16_16 FLOAT (1204),
2_10_10_10 and R8 (fewer). Each one expands to 33,177,600 bytes. Float T#s cannot take the
resident producer view: they need the CPU's special-value check (`texture_float_admission`).

### Why the identity changes

The CPU snapshot cache (`native_textures.rs` `Entry`, bounded at 128 MiB and 256 entries) charges
an entry for `raw + linear + pixels`. A 1080p expanded entry is about 8.3 + 8.3 + 33.2 = 50 MB, so
the cache holds two such textures and a few small ones. The GBuffer pass samples more than that
in a repeating draw order. An LRU cache under a cyclic access pattern larger than itself hits
nothing: `evictions` ≈ `detiles` per submit, and only 39 of about 1025 lookups find their entry.

The eviction removes the whole entry, including the generation proof and the version's `id` and
`allocation`. The next lookup has no entry, so:

- the guest bytes are read again (`checked_bytes`), every block counts as dirty, and every row is
  detiled and converted again;
- the new `TextureData` gets a new `id` and a new `allocation`
  (`old_data.map_or(id, |d| d.allocation)` with no old data).

The Vulkan cache (`vulkan/src/texture.rs`) is keyed by `id`. It reuses an idle image in place only
for the same `allocation`. So each reconversion misses, creates a new image and staging buffer,
and uploads 33 MB. Meanwhile the previous version of the same texture still sits in the Vulkan
cache, which has a 1 GiB idle budget, with the same pixels, until a trim removes it. The Vulkan
cache could have served the draw, but the CPU cache had lost the identity that names it.

The other candidates do not match the evidence:

- **Changed guest bytes.** These would show up as refreshes of an existing entry. Almost every
  lookup found no entry at all (evictions ≈ detiles). The log cannot tell how many of the
  textures really changed, because an evicted entry leaves no bytes to compare. The new
  diagnostic below measures it.
- **Untracked imports.** `imported_*` counters are 0 for the whole run. The import path is not
  used for textures.
- **The per-call id.** A new id is minted only on a refresh. Hits return the cached version.
- **Anisotropic expansion.** It is real, but small next to the 1080p expansions.

## Change

`graphics/runtime/src/native_textures.rs`, `native_textures_host.rs`, `draw.rs`:

- **Demotion instead of eviction under the byte bound.**
  - `Cache::make_room` replaces the three copies of the eviction loop (CPU path, GPU-tiled path,
    `get_packed_as`).
  - Past 128 MiB (`ENTRY_BYTES`), it takes the least recently used charged entry. If that entry
    is a CPU-converted version (`tiled: None`), it is **demoted**: `raw` and `linear` are dropped,
    and the generation proof (`spans`) and the immutable `Arc<TextureData>` (id, allocation,
    pixels) are kept. Any other entry is evicted, as before.
  - Past the entry limit, the least recently used entry is evicted. The limit is now 1024,
    because demoted entries are small.
- **Charge.**
  - A full entry is charged `raw + linear + pixels`, as before.
  - A demoted entry is charged its pixels only when it is their sole owner
    (`Arc::strong_count(pixels) == 1`). While the Vulkan image of that version exists, it holds the
    same `Arc<[u8]>` (`Image::pixels`) and charges it to the Vulkan budget
    (`Image::retained_bytes`). So a demoted entry costs no CPU memory beyond what the Vulkan cache
    already accounts for.
- **Hit.** A demoted entry serves the existing generation hit (`Entry::unchanged`: every span
  tracked, spans and generations equal), with the same id. The Vulkan cache then hits on that id.
  There is no read, detile, conversion, image creation or upload. The proof is the existing write
  tracking and generation machinery; nothing new certifies content.
- **Refresh.**
  - A demoted entry has no bytes to diff against. When its generations differ or are unknown,
    it is refreshed in full: every block is dirty and every row is converted, as for a new key.
  - It keeps its `allocation`, so the Vulkan cache updates the idle image in place.
    `changed_rows` diffs against the image's own previous pixels.
  - In `get_packed_as` a demoted entry always counts as changed.
- **Bound.** When the Vulkan cache drops a version, a demoted entry becomes the sole owner of
  those pixels and is charged again. The bound is applied again at three points:
  - `make_room` runs on every insert;
  - `Cache::rebound` runs before each draw's texture planning while an entry is demoted. It
    compares the Vulkan `image_evictions` counter with the value it saw last and scans only when
    the Vulkan cache evicted something since then (a submit-end trim or a within-submit trim).
    So pixels that a within-submit trim leaves with demoted entries are bounded before the next
    draw, even in a submit that only hits (review 1 P2-1);
  - `Cache::end_submit`, called in `DrawEngine::end_submit` after the Vulkan trim, applies the
    bound again.

  None of these does anything unless an entry was demoted. The demoted owner of CPU-only pixels
  is evicted first. Until then, such an entry can still serve a hit, and the Vulkan cache
  re-uploads its pixels without reconverting them.
- **Diagnostics.** `NativeTextureStats` has three new fields, printed in the `phase=textures`
  line:
  - `demotions`;
  - `identity_hits`: generation hits served by a demoted entry;
  - `refreshes`, filled only under `OPGPU_PROFILE_SYNC`: detiles by reason (`new`, `changed`,
    `untracked`, `demoted`) and shape (`df/nf`, size, levels, host format), each with
    [count, output bytes]. It holds at most 64 shapes plus `other`.

GPU-tiled and imported entries are never demoted. Their pixels are shared with their own
`TiledData`, so a reference count would not show whether the Vulkan cache holds them.

## Correctness

- **Same proof as before.** A demoted hit returns a version only when the generation hit of a
  full entry would also have returned it. Untracked spans never hit a demoted entry. Under
  ADR-019, write tracking proves that guest memory did not change. An overlapping pending GPU
  write makes `DrawBacking::generation` return None, which forces a refresh.
- **Diff hazard.** A demoted entry's empty `raw` and `linear` are resized to zeros before the
  refresh. Without the full-refresh rule, `read_changed` and `detile_changed` would treat guest
  bytes that happen to be zero as unchanged and keep old pixels in those rows. The rule
  (`old_data` None, `allocation` kept) prevents that. A test writes zeros over non-zero texels of
  a demoted texture.
- **Versions stay immutable.** A refresh never mutates a shared `pixels` (`Arc::make_mut` copies).
  A prepared draw keeps its own `Arc<TextureData>`.

## Celeste

- **No change by construction.** In the Celeste A/B log `ab2/main1.log` (13488 submits), the
  last `phase=textures` line reports CPU snapshot `evictions: 0`. Celeste never reaches the byte or
  count bound. It never demotes and never runs the `end_submit` scan, and its eviction order is
  untouched. The hit path gains one add (`identity_hits`). The `refreshes` map is filled only
  under `OPGPU_PROFILE_SYNC`. No route, format, sampler, SPIR-V, pipeline key or planner record
  changes, so the S35 ln14 byte-identity audit (shader outputs) is unchanged by construction.
- **Not run.** The capture harness was not run. It is not in the repository (temporary in
  earlier tasks).

## Tests

`graphics/runtime/src/native_texture_demotion_tests.rs` (host, no GPU):

- `unchanged_textures_past_the_byte_bound_keep_their_version_while_vulkan_holds_it`:
  - Setup: eight 1024x1024 RGBA8 textures expanded to RGBA32F (24 MiB charged each). The test
    holds each version's pixels, as `Image::pixels` does.
  - Bound: three demotions and no eviction.
  - Repeat use: all eight are generation hits with the same id and pixel buffer. Detiles,
    converted bytes and checked bytes stay unchanged, and `identity_hits` is 3.
  - Guest write: 4096 zero bytes (row 0, exactly one 4 KiB block) written over a demoted texture
    refresh it in full and correctly. Row 0 is all zero and row 1 is still 17/255. The new
    version has a new id and the same allocation, and the old version is unchanged.
  - With the full-refresh rule reverted (`old_data` kept for a demoted entry), this test and
    the untracked one fail ("row 0 is the guest's zeros"). That is the zero-filled-snapshot
    hazard of review 1 P2-2.
- `versions_the_vulkan_cache_dropped_are_bounded_at_submit_end_and_reconverted`:
  - With the pixels shared, `end_submit` evicts nothing.
  - Once the holders drop, the charge exceeds 128 MiB and `end_submit` restores the bound.
  - Evicted textures are reconverted with correct texels and counted under `new` in `refreshes`.
- `untracked_demoted_entries_never_hit_but_keep_their_allocation`:
  - Without generations, a demoted texture is refreshed in full into the same allocation (reason
    `demoted`), with the same row 0 and row 1 checks.
  - A full untracked entry still hits by byte comparison.
- `vulkan_evictions_inside_a_submit_rebound_demoted_pixels_before_the_next_draw`:
  - After a run of hits only, the holders of three demoted versions drop and the charge exceeds
    128 MiB.
  - `rebound` with an unchanged eviction count does nothing. With a new count it restores the
    bound, and a repeated count does nothing.
  - Versions still held by Vulkan keep hitting.
- `packed_snapshots_demote_and_hit_the_same_way`: `get_packed` (host formats, shaped views,
  anisotropic chains) with ten 2048x1024 snapshots. Two demotions, hits with unchanged ids, and a
  guest write refreshes into the same allocation.

The Vulkan side is unchanged: a version with a known id hits `Textures::images`
(`fitting_working_set_reuses_images_across_submits_without_recreation`).

Validation (Mac, lld, no C compiler) uses `cargo test --lib --tests --no-fail-fast` in
`graphics/runtime`. The library has 614 passed, 38 ignored and 1 failed. All integration suites
pass, including `draws` with 164 passed. The failure, `vhost::tests::profile_sync_logs_rejections_once`,
is the known failure on main. `graphics/vulkan` and `graphics/gcn-spirv` are not changed.

## Expected effect on LN

Per GBuffer submit, on the next run with `OPGPU_PROFILE_SYNC=1`:

- **If the 1080p textures are unchanged and generation-tracked during the pass:**
  - `detiles`, `converted_bytes`, `checked_bytes`, `images_created`, `uploaded_bytes` and
    `image_evictions` fall from about 1000 / 11 GB / 2.5 GB / 960 / 11 GB / 970 to the number of
    really changed textures plus their first use;
  - `identity_hits` and `image_hits` rise by about as many lookups as the misses fall;
  - `demotions` shows the CPU bound at work;
  - `tiling_us` falls with `detiles`;
  - `texture_trim_within_submit` lines become rare, because few images are created.
- **The limit is now the Vulkan cache.** A retained 1080p RGBA32F version costs about 100 MB
  (33 MB image, 33 MB staging and 33 MB pixels; `Image::retained_bytes`). The idle budget is at
  most 1 GiB, scaled by the memory plan, so about ten such versions stay warm across draws. If the
  pass samples more distinct ones, the Vulkan cache evicts them in LRU order, the demoted entries
  lose their shared pixels, and reconversion returns.
- **Reading the `refreshes` map:**
  - `demoted` or `new` refreshes of the same shapes repeating every submit mean the Vulkan budget
    is too small for the set;
  - `changed` or `untracked` refreshes mean the guest bytes really change, or the spans are
    untracked.

## Follow-ups (not changed)

- **Smaller idle 1080p versions.** An idle, ready CPU-uploaded image keeps its staging buffer and
  its pixels for in-place row updates. Releasing the staging of idle images would triple the
  number of versions the Vulkan idle budget holds. This changes the Vulkan cache's reuse path and
  needs its own review.
- **A cheaper representation.**
  - For 8-bit UNORM sources, RGBA16 UNORM or native RGBA8 storage would be 2-4× smaller.
  - For 16 FLOAT and 32 FLOAT single-component sources, native R16F or R32F with a swizzle would
    be 2-8× smaller.
  - None of these is bit-exact by the Vulkan specification against the current exact RGBA32F
    conversion and filtering. The same argument applies to the ASSUMED 1 LSB of the compact
    route. Each would need an owner decision and a new accepted gap in ADR-019, so none is
    proposed here.
