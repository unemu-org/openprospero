# S35: guest import windows, release and size

2026-12-09, bead op-j98. Target implementation on `fix/s35-import-windows`, on top of
`fix/s35-gpu-memory-budget` (not merged yet; its note is `s35-gpu-memory-budget.md`).
No architecture or ADR files changed; the proposed amendment text is at the end. No VMs,
board jobs or pushes. The board was only read (`~/op-private/s35-ln22`).

## Problem

Little Nightmares run ln22 on the BC-250 (GTT 7.42 GiB, VRAM carveout 512 MiB) died again
with `radv/amdgpu: Not enough memory for command submission` at ctx 3 submit 911 (t = 147 s).
The memory line had `import_windows=24 import_bytes=6441664512` (6 GiB of 256 MiB windows)
and a live usage of 7.4 to 7.8 GiB. Celeste on the same board holds 16 to 18 windows
(4 to 4.5 GiB). `graphics/vulkan/src/host_import.rs` imported a 256 MiB window on first use
and kept it until device teardown.

From `opgpu-backend.log` of ln22 (read-only):

- 4 windows were imported early (lines 43 to 333), then 20 in one burst inside ctx 3
  submit 487 (lines 2728 to 2766, `execute_us=3522677`). That burst is one wide mirror
  probe: a draw whose read set is unknown makes every GPU-readable page resident, and an
  importable page is imported before any copy slot is assigned (chapter 09, amendment
  op-xe1.22).
- In 12 of those windows (offsets 2.25 to 5.25 GiB) the first request is the window's first
  page: a physically contiguous GPU-readable range of about 3 GiB, probed in VA order. The
  other 12 windows were first touched at an inner offset.
- The plan at t = 147 s had `idle=1178239616` with every cap at the floor or near it and
  `evicted=0` (task 2, below).

## Why 256 MiB windows, and what keeps a window alive

A window is a fixed slice of the shared RAM file: `import_window` cuts the aligned region
into a grid from the region start, so every guest page belongs to exactly one window and
two live buffers never alias the same page. The size was chosen for Apple Silicon (few
`MTLBuffer`s, one per 256 MiB). On RADV each window is a udmabuf-backed GTT BO, and because
the device uses buffer device addresses RADV validates every BO with every submission (the
global BO list). One readable 4 KiB page pins its whole window in GTT.

Holders of a window, by lifetime:

| Holder | What it keeps | Lifetime |
| --- | --- | --- |
| Shader mirror (`runtime/src/mirror.rs`, per retained context, draws and compute) | raw frame BDAs in `imported`, spans, buffer tables, uploaded table words | until the mirror drops or a rebuild drops the page; imported pages never leave residency otherwise |
| Batch commands and sealed/joined intervals (`batch.rs`: destinations, depth planes, held depth, texture and surface sources) | `ImportedRange`, `import_copies` buffers | until the interval is observed (`end_submit` discards at the boundary) |
| Draw engine resident colour/depth, held depth, pending draws (`runtime/src/draw.rs`) | `ImportedRange` across submits | until flushed; quiescence check |
| Native texture cache entries and resident views (`runtime/src/native_textures.rs`) | `ImportedRange` in `TextureData` | until discarded |
| Fragmented views and cached read views (`host_import.rs`) | parts and frame tables | until `retire_views` |
| Texture images not yet converted (`texture.rs`, `GpuImage.dispatch`) | the import address in a recorded dispatch | until the image is ready (`ready` set at completion) |

Vertex, index and constant buffer views are mirror spans and buffer tables, so the mirror
covers them. No descriptor set binds an import buffer: imports are read through BDAs and
`cmd_copy_buffer` in the recording that validated them.

In ln22 almost all windows are held by the ctx 3 mirror after the wide probe, so releasing
unreferenced windows alone cannot fix ln22. The window size is the larger lever: a sparse
readable page set still pins whole windows.

Celeste r26 capture (`t5-capture-r26`, `window-000-submit-1200.opgpdump`, Mac, read-only):
186 MiB of GPU-readable pages in the captured MAPs. Bytes pinned by the windows that touch
them, per window size:

| Window | 256 MiB | 128 MiB | 64 MiB | 32 MiB | 16 MiB | 8 MiB | 4 MiB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Pinned MiB | 1792 | 1024 | 704 | 576 | 384 | 304 | 240 |

The capture holds only the captured working set, not every live MAP, so the real numbers are
larger. The ratio is the point: 64 MiB windows pin 60% less than 256 MiB ones for this
layout. ln22's 3 GiB contiguous block stays imported at any size; its 12 sparse windows
(3 GiB) are where smaller windows save memory.

## Design

### 1. Window size per contract

`RADV_WINDOW_BYTES = 64 MiB` under the RADV contract; MoltenVK keeps 256 MiB
(`host_import.rs`, `import_window_bytes`). The grid is unchanged in kind (fixed, from the
aligned region start), so the no-alias rule holds; 64 MiB refines the 256 MiB grid.

- Cost on RADV: at most 4 times as many BOs in the global list (ln22's 6 GiB would be 96
  BOs at worst). Import creation cost is per byte, so smaller windows cost less in total.
- Semantics: a request that crosses a window edge already became a fragmented 4 KiB view
  (`join_imports`); with smaller windows a large physically contiguous surface crosses an
  edge more often (an 8 MiB target crosses a 64 MiB edge with probability 1/8). Mirror
  probes are per page and never cross. This is the one change that can move Celeste's
  steady state on the BC-250 (a crossing surface reads through a frame table); it needs the
  board check below.
- MoltenVK stays at 256 MiB: no separate GTT limit on unified memory, and MoltenVK makes
  every BDA buffer resident per encoder, so more buffers would cost per draw on the Mac.

### 2. Window identity, lookup and pins

- `Imports.entries` are slots (`Option<Entry>`) with a free list, a
  `(file identity, start, end) -> slot` hash map (was a linear scan per 4 KiB part), and a
  unique window id per import. `ImportedRange` carries the window id; `imported_buffer`
  requires slot and id to match, so a stale range never resolves to a window that reuses
  its slot. Fragmented views keep their epoch check and retire on every release.
- `ImportPin` (an `Arc` the entry also holds) marks a window as referenced. The mirror
  takes one pin per window it holds addresses in (`import_windows: base -> (pin, pages)`),
  counts pages per window, carries pins across an inheriting rebuild and drops a window's
  pin with its last page. The probe pins a window once per plan, not per page. A mirror
  dropped (third context, context destroy, rebuild without inheritance) drops its pins.
- `last_use` per window is stamped on every lookup (`import_shared`, `imported_buffer`,
  cached read view hits) with a submit serial that `Vk::end_submit` increments.

### 3. Release

`Vk::release_idle_import_windows` releases every window that has a buffer, no pin besides
its own, and no use for `RELEASE_AGE = 64` completed submits, only when the live memory plan
is constrained (`scale_ppm < 1 000 000`). The draw engine calls it at the end of a submit, at
the same point and under the same conditions as fragmented-view retirement
(`retire_import_views`): after `Vk::end_submit` observed every interval, with no resident
colour or depth target, no held depth and no pending draw, and after it dropped every
imported texture cache entry and resident view (`discard_imported`). The device then

1. takes the queue lock, refuses if a texture image still has an unobserved GPU conversion
   (its next upload would replay a recorded dispatch with a window address), takes the lane
   batch lock and refuses unless the batch is quiescent (no recorded commands, no sealed
   intervals, no join group, so nothing in flight);
2. removes the candidates from the index, updates the live gauges (`regions`,
   `imported_bytes`) and the totals (`released_windows`, `released_bytes`), retires all
   fragmented and cached read views;
3. destroys each window's buffer and memory, then unmaps its CPU alias (host-pointer path);
4. logs `opgpu: phase=host_import_release windows= bytes= live_windows= live_bytes=
   released_windows_total= released_bytes_total=` once per round that released something.

The next plan refresh sees the lower `imported_bytes` and raises the idle caps. A released
window is imported again on its next use, with a new id, exactly as on first use.

Safety argument: a window is destroyed only when (a) no GPU work of the lane can use it (the
batch is quiescent after `end_submit` observed every fence; the queue lock keeps new work
out), (b) no mirror can upload or reuse an address into it (no pin), and (c) no cached
`ImportedRange` or view can reach a recording without revalidation (resident targets and
pending draws absent, texture entries and resident views discarded, views retired, image
conversions all observed; any stale direct range fails the id check). These are the same
preconditions the reviewed view retirement uses, plus the pin and the conversion check.

### 4. Celeste

No per-draw work is added: lookups became a hash probe instead of a linear scan, plus one
stamp. The release check runs once per submit and scans at most a few dozen windows. On the
Mac the plan is never constrained, so no window is ever released and the window size is
unchanged: the Mac's steady state is the same. On the BC-250 Celeste's plan is constrained
(scale 0.196 in the memory-budget note), so a window that Celeste stops using for 64 submits
and no mirror pins is released. Windows Celeste uses every frame are stamped or pinned and
stay. A release round also drops Celeste's imported texture entries once, which costs one
re-import of those textures.

## Task 2: `evicted=0` while idle exceeds the caps

The plan's `idle` included idle texture images that no cap can evict:

- `texture_idle_limit_for` keeps the texture working set (`ImageBudget` high-water peak, plus
  one maximum-size image) at any scale, up to `texture_idle_base` (1 GiB on the BC-250),
  because those images return next submit.
- The texture trim runs after the plan in `end_submit`, so `apply_memory_plan` never counted
  texture evictions, and it did not count target pairs either.

In ln22 the buffer, staging, depth and colour pools were already within their caps, targets
were capped earlier at 33 MiB, so about 0.9 GiB of the 1.15 GiB was the texture working set.
Counting it as reclaimable room raised the scale from the floor to 0.19.

Fix (`memory_budget.rs`): the plan takes `protected` idle bytes, the part of the texture idle
the trim keeps at the floor scale (`Textures::kept_idle_bytes` at
`texture_idle_limit_at(working_set, MIN_SCALE_PPM)`). Protected bytes are usage, not room:
`room = free + (idle - protected) - reserve`; without the extension they are added to the
estimated usage. The `phase=memory_budget` and summary lines show `protected=`;
`evicted=` now includes target pairs. Recording admission and the texture working set are
unchanged. On Celeste (BC-250) this lowers the scale somewhat; the caps stay above Celeste's
measured idle bytes (buffer cap about 150 MiB against 125 MiB idle at scale 0.15).

Not changed: the working-set peak never decays, so a loading spike keeps up to 1 GiB of
textures as protected idle for the rest of the run. Decaying it under pressure would trade
re-uploads for memory; a separate decision.

## Tests

- `host_import.rs` `window_release_tests` (no GPU): release needs pressure, age, no pin and
  a buffer; failed windows are never released; touched windows do not age; release is a
  no-op with recorded work or without pressure, destroys exactly the released buffer and
  memory (lifetime mock events), keeps the pinned window, invalidates stale ranges even
  when a new window reuses the slot, and retires views; the RADV grid refines the 256 MiB
  grid and every page has exactly one window.
- `host_import.rs` `import_release_round_trip_on_the_device` (ignored, MoltenVK passed on
  this Mac): import plus CPU/GPU round trip, pinned window survives aging and a release, the
  unpinned window is released after `RELEASE_AGE` submits, the stale range fails, a new
  window takes the slot and round-trips again.
- `mirror.rs` `mirror_pins_keep_import_windows_until_the_mirror_drops` (ignored, MoltenVK
  passed): a wide mirror pins its window with 32 pages; an UNMAP rebuild inherits 16 pages
  and the pin; release refuses while the mirror lives and releases once it drops; a new
  mirror re-imports and pins a fresh window.
- `memory_budget.rs` `protected_texture_idle_is_usage_not_room`.

Runs on the Mac (MoltenVK, Apple M5 Pro), `RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`CC=/usr/bin/false`, `CXX=/usr/bin/false`:

- `graphics/vulkan` `cargo test --no-fail-fast`: 264 passed, 18 ignored. With
  `--include-ignored`: 279 passed, 3 failed, the three `pooling_gpu_tests` that fail on the
  base too.
- `graphics/runtime` `cargo test --no-fail-fast`: library 544 passed, 1 failed
  (`vhost::tests::profile_sync_logs_rejections_once`, fails on the base too); every
  integration suite passes (draws 145, 193 ignored). `cargo test import -- --include-ignored`:
  library 28 passed; draws 48 passed, 6 failed. The same 6 `host_import::interval_*` GPU
  tests fail on the base commit 45b9643b in the same run mode (eager-prefix and
  orphaned-allocation assertions that depend on timing).
- Celeste r25/r26 capture audit (method of the LN14 handoff: compile every distinct
  captured program with its ABI and compare SPIR-V and specialization keys byte for byte,
  base 45b9643b against this branch): 26 programs, 52 files, identical. Expected, since no
  shader or key code changed.

## Board check needed (not run here)

1. Celeste on the BC-250, same build A/B against `fix/s35-gpu-memory-budget`: fps,
   `import_windows`/`import_bytes`, `host_import_fallback` reasons (crossing fragmented
   views), any `host_import_release` lines.
2. Little Nightmares (ln23): whether 64 MiB windows keep `import_bytes` well below 6 GiB,
   and whether `host_import_release` fires.

## Follow-ups, not done here

- A hard import budget (refuse a new window when the plan has no room, so the page is copied
  or the draw refused by name instead of the submission failing) would bound import bytes
  absolutely. It changes visible output under pressure and needs an owner decision.
- A wide mirror imports every GPU-readable page, including pages no draw reads. Importing
  only proven read sets would cut the 3 GiB block too, but changes the op-xe1.22 rule.

## Proposed amendment text

For `docs/architecture/09-graphics.md`, after the 2026-12-04 zero-copy amendment (replaces
"Windows are pinned on first use and released at device teardown after GPU completion"):

> **Amendment 2026-12-09 (op-j98): import windows are smaller on RADV and released when
> unreferenced.** Under the RADV contract a window is 64 MiB (MoltenVK keeps 256 MiB); the
> grid stays fixed from the aligned region start, so no page is in two windows. A shader
> mirror pins every window its tables point into. At the end of a submit, with every
> interval observed, no resident target, held depth or pending draw, imported texture
> entries dropped and views retired, the device releases windows that no mirror pins and
> that were not used for 64 submits, only while the live memory plan is constrained. A
> released window is imported again on next use. Stale ranges fail validation by window id.

For `docs/adr/ADR-019-gpu-resident-async-rendering.md` context ("256 MiB windows"): add
"(64 MiB on RADV, released when unreferenced under memory pressure; chapter 09 amendment
2026-12-09)".

## Review 1 fix

2026-12-09. Review: `/private/tmp/op-s37/s35-importwin-review1.txt`, against
`8238a54f`. It contains two P1 findings and no additional P1/P2 findings.

- **Compute mirrors retained after context destruction.** `DrawEngine::forget_context`
  now calls `compute_gpu::State::forget_context`, dropping that context's compute
  mirror and its import pins. It also clears the compute upload certificate when
  it names that context; another context's certificate and mirror survive. This
  covers both `Runtime::destroy` and MAP authority revocation through the existing
  `forget_context` callers. Compute dispatches observe their fence before returning,
  so teardown cannot drop a pin while that dispatch still reads its table.
- **Abandoned conversions vetoed every window release forever.** Submit-end texture
  trimming now evicts an unready GPU conversion when only the cache owns its image,
  regardless of the retained-byte budget. This includes cancellation before submission,
  preparation/descriptor failure, pipeline failure and cancelled suffixes after a
  completed prefix. A queued command, submitted interval or recovery owner prevents
  eviction until it releases its `Arc`. The entire invalid image version is evicted:
  clearing only `gpu` or marking it ready would allow sampling uninitialized texels.
  A subsequent use prepares the version again from a validated import. Successful
  conversions still keep their warm texels and retire conversion storage normally.
  Thus `pending_gpu_conversions()` stops vetoing release at the first trim after
  the last abandoned owner drops; failed release attempts no longer repeatedly
  discard CPU texture entries because of a cache-only abandoned conversion.

### Holder and release-path audit

The table lists storage, including derived raw addresses, rather than only direct
`ImportPin` fields. A raw address that remains in inactive storage is not permission
for a later dispatch: reuse must pass the indicated validation/upload path. Release
still requires pressure, age, no external pin, runtime attachment quiescence, no
unobserved conversion and a quiescent Vulkan lane under the submission lock. The
current single-active-lane restriction remains part of this argument.

| Holder | Imported capability/address | Context destruction / authority revocation | Normal release, eviction and errors |
| --- | --- | --- | --- |
| `host_import::Entry` in device `Imports` | Own `ImportPin`, buffer BDA, shared fd and optional CPU alias | Physical windows are shared by contexts; destroying one context drops its consumers, not other contexts' windows | Its own pin count of one does not prevent reclamation. `take_releasable` removes eligible entries; `Entry::destroy` destroys buffer/memory before unmapping. Failed imports have no buffer/pin/allocation and stay negative-cached until device drop. |
| `mirror::ResidencyPlan` and the probe's local pin vector | Temporary pins and entering-page BDAs | Stack-local preparation cannot survive serialized teardown | Successful commit clones each required pin into the mirror before the plan drops. Probe/admission errors and abandoned plans drop every temporary pin; the previously coherent mirror remains pinned. |
| Draw `mirror::Cache` / `Mirror::import_windows` | One counted pin per window; raw page BDAs in `imported`, `spans`, `bytes` and cached `BufferTable::{words,bytes}` | `forget_context` removes the mirror and draw upload certificate | Third-context LRU eviction and non-inheriting rebuild drop the mirror. Inheriting rebuild clones required pins first. Last-page removal calls `unpin_import_page`. Failed refresh retains the old coherent owner or drops the failed local replacement. |
| Compute `State::mirrors` / its `Mirror::import_windows` | Same pins, raw page BDAs and table words as the draw mirror | **Fixed:** `State::forget_context` removes the mirror and matching `uploaded` certificate | Two-context LRU eviction/rebuild follows the same mirror paths. Refusal may keep a warm, still-pinned mirror, but context teardown now releases it without another compute dispatch. |
| Draw `parameter_tables`, `LaunchSnapshot` / `LaunchSource::Shared`, upload/launch command bytes | Cloned buffer-table words containing raw imported BDAs | Previously queued work must finish/discard before a release round; mirror teardown alone does not permit release during recording | Table scratch is replaced on the next preparation. Commands retain immutable snapshots through prefix replay; command drop clears recycled storage. Unsubmitted failures drop their snapshots. Lane quiescence blocks window release while any command/interval can replay an older table. |
| Draw context heaps, shared heap cache and compute guest buffers | Uploaded copies of mirror/table words; shader push pointers reach them | Draw heap retention removes destroyed-context heaps; matching draw/compute upload certificates are invalidated | Heaps retire after recorded users finish. Inert old words can remain in allocated storage but cannot be reused as valid tables: mirror refresh and upload certificates require replacement/full upload. Compute dispatch/readback is synchronous; its errors invalidate uploads or fail-stop on uncertain completion. |
| Runtime `Resident`, `ResidentDepth::frame`, `DepthFrame::{source,plane_sources}`, `held_depth`; interval-owned copies | Direct/fragmented `ImportedRange` for colour, Z, stencil and metadata | Protocol context destruction flushes resident work before `Runtime::destroy`; resident token caches retire the context. A direct API caller retaining attachments still blocks reclamation | `flush_mode`, held-depth publication, completion and failed-draw cleanup consume/drop these fields. `DrawEngine::end_submit` requires no resident colour/depth, held depth or pending draw; intervals must already be joined. An error that retains an owner conservatively retains every window until retry/discard or engine drop. `Pending` itself stores packet/checkpoint metadata, not imported BDAs. |
| Runtime native texture `Cache::entries` and `resident_views`, plus local/cloned `TextureBinding` / `TextureData::tiled` | `TiledData::imported`, including fragmented view addresses | Cache keys include context and freshly resolved physical spans; stale ranges are not independent authority. Before window release every imported entry/view is discarded | Ordinary bounded cache eviction drops descriptors. `discard_imported` removes both entry kinds before release; `discard_import_views` removes imported entries before view retirement. Local preparation errors drop bindings; queued GPU image owners are covered separately below. |
| Vulkan `Batch::commands`, `SealedInterval::{commands,destinations,depth_planes,held_depth}`, `JoinGroup`, `Recording` and recovery owners | LOAD/depth `TransferPlan::{source,plane_sources}`, publication ranges, raw copy buffers, launch tables and `Prepared::textures` | They are observed/discarded before device teardown; live work makes `Batch::quiescent()` false | Join/prefix recovery retains commands and snapshots through fence observation and replay. `discard_batch` observes submitted intervals before clearing commands/owners. Preparation/cancellation drops unsubmitted owners. `end_submit` defensively discards sealed/joined work. No live recording is freed just because a context mirror disappeared. |
| Vulkan texture `Textures::images`, `Descriptors::images`, `Image::gpu` / `GpuImage::dispatch` | A recorded dispatch embeds the imported source BDA; `Arc<Image>` tracks queued/fence/recovery users | Device-wide versions can survive a context, but unready versions veto window release while referenced | Completion marks the image ready; the dispatch cannot replay then. Exclusive completed versions retire `gpu` buffers on trim. **Fixed:** exclusive unready versions are evicted even below budget after cancellation/failure. Ordinary budget eviction and final image drop also destroy conversion resources. Descriptor allocation cache entries keep identities/samplers, not images or import addresses. |
| `Imports::views`, `view_keys` and `read_views` / `ReadView::range` | Fragmented frame-table BDAs, direct parts and cached checked ranges | They are device-wide and cannot retire while queued/retained consumers need them | Window release retires every view/read-view before destroying windows. Explicit view retirement requires runtime caches invalidated and commands retired. Epoch/window-id checks reject stale handles; cached hits stamp every referenced window. Read-view cache replacement drops fd identity owners. |
| Local `Publication`, `SurfaceDispatch`, `import_copies` results and immediate command chains | Validated destination/source BDAs or raw `VkBuffer` copy handles | Borrowed/stack-local operations finish under serialized submission before teardown/release | Ranges are validated before address assembly. Locals and scratch survive the synchronous command chain/fence; preparation errors drop them before submission. A persistent texture dispatch is covered by the image row. Native surface snapshots clear imported `source`/`plane_sources` when reserving their private baseline; retained `SurfaceResult`s do not pin guest windows. |

On normal process/engine exit, `Vk::drop` observes/discards lane intervals and retires
heaps, then the last `Device::drop` destroys import windows/views, texture versions
and device resources. Pins contain metadata only, so dropping remaining mirror pin
objects afterward cannot call a destroyed device or replay a BDA. On unconfirmed
submission completion, `finish_submission`/`fatal_in_flight` deliberately retain
owners and call `_exit(70)` without unwinding; only process/driver teardown releases
them. This is the required safe alternative to freeing possibly live GPU memory.
`SharedRegion`/shared-layout fd metadata and `ImportedRangeIndex` coverage counts
are not additional BDA owners; public copied `ImportedRange` handles always require
validation before use.

### Regression coverage and validation

- Unit `context_teardown_removes_compute_mirror_and_matching_upload_only`: teardown
  reaches the separate compute cache, preserves another context and its upload
  certificate, clears the matching certificate, and tolerates repeated revocation.
- Ignored device test
  `destroyed_compute_context_releases_imports_without_another_dispatch`: execute an
  authored compute kernel against 2 MiB of shared readable memory, prove its mirror
  pins the import, destroy the runtime context, then age/release at draw submit
  boundaries without another compute dispatch.
- Unit `abandoned_conversions_are_evicted_below_budget_after_last_owner_drops`:
  cancellation and injected descriptor failure after caching an imported conversion;
  retained owners protect it, then submit-end trimming evicts the invalid version
  below budget and clears the pending-conversion veto.
- Extended `pipeline_compile_failure_recovers_prefix_and_cancels_later_intervals`:
  attach unready conversions to the failed draw and cancelled suffix, exercise both
  an earlier shader fault and pipeline failure, retire the prefix fences/recovery,
  and verify no unready conversion remains after trim. The completed-conversion
  reuse test now expects cancellation to evict the abandoned version and prepares
  the next use again.
- Ignored device test
  `abandoned_import_conversion_releases_windows_on_the_device`: a live conversion
  owner initially vetoes release; cancellation plus trim releases both its source
  and an unrelated aged window. Stale ranges fail; fresh import/preparation and a
  fenced conversion succeed.

Validation results are recorded below after the Rust-only runs. No shader/key
implementation, architecture/ADR file, C source, VM, pin file or build patch changed.
No commits, pushes or Beads closures. `bd prime`/`bd show op-j98` could not open the
shared Dolt database (`openat LOCK: operation not permitted`); task tracking could
not be updated from this worktree's sandbox.

Final results (macOS, Rust only):

```sh
RUSTC_WRAPPER= \
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/impw-target \
CC=/usr/bin/false CXX=/usr/bin/false \
cargo test --lib --tests
```

- Vulkan: **265 passed, 19 ignored**. This includes the extended pipeline-failure
  regression and the new cancellation/preparation-failure regression.
- Runtime library: **540 passed, 8 failed, 35 ignored**. Seven existing colour-block
  tests fail at instance creation with `ERROR_INCOMPATIBLE_DRIVER`; the eighth is
  `vhost::tests::profile_sync_logs_rejections_once` (36 log lines versus 16). Running
  the unmodified `HEAD 8238a54f` library in the same environment reproduces exactly
  those eight failures (**537 passed, 8 failed, 34 ignored**).
- Runtime repeated with `--no-fail-fast` to finish every test target: all **19
  integration suites pass (360 passed, 232 ignored)**; only the library target fails
  for the eight baseline reasons above. The draw suite is 145 passed, 193 ignored.
- Both new ignored GPU tests were explicitly invoked with
  `VK_ICD_FILENAMES=/private/tmp/op-s37/moltenvk-icd.json`. Both fail at Vulkan
  instance creation with `ERROR_INCOMPATIBLE_DRIVER`, before their device-dependent
  assertions. They compile, but MoltenVK execution remains unverified here.
- Negative controls: temporarily restoring the old teardown/trim behavior makes
  each of the three focused unit regressions fail (compute teardown, abandoned
  conversion and pipeline-failure/cancelled-suffix cleanup). Restoring the fixes
  makes them pass. All temporary source substitutions were restored.
- Celeste r25/r26: generated SPIR-V and specialization fields for every distinct
  captured program on both unmodified `8238a54f` and the fixed tree. **26 modules
  and 26 keys, all 52 files byte-identical**. The temporary capture harness was
  removed; comparison hashes are in
  `/private/tmp/op-s37/impw-r1-celeste-comparison.json`.
- Logs: `/private/tmp/op-s37/impw-r1-{vulkan,runtime-all,runtime-baseline}.log`,
  `impw-r1-{vulkan,runtime}-gpu.log`, `impw-r1-negative-{0,1,2}.log` and
  `impw-r1-celeste{,-baseline}.log`. `RUSTC_WRAPPER` was cleared because the
  configured `sccache` cannot launch under this sandbox. `CC`/`CXX` were disabled
  throughout compilation; no C build/link command or VM was run.
- `git diff --check` passes. `/private/tmp/op-s37/impw-target` was deleted after
  validation. Changes remain uncommitted on `fix/s35-import-windows`.

## op-yk8

2026-12-09. Review-debt fix in the GPU memory area, from part A of
`/private/tmp/op-s37/s35-mem-cbdb-review.txt`: "A summary immediately after a
budget-refreshing submit queries the driver again; successive import-changing
submits also bypass the interval through `State::due`."

Driver sampling now has its own 250 ms cache gate under the budget-state mutex.
Import changes and forced refreshes still recalculate idle caps immediately, but
use the cached heap sample until the sampling interval expires. An unusable sample
also consumes the interval. `memory_report` copies the cached sample and applied
plan without querying the driver or advancing the sampling clock/counter. The
creation-time heap query seeds that same cache, avoiding an immediate duplicate
query when the initial plan is applied after the import probe. Recording admission
and the texture working-set rules retain their existing calculations.

Regression coverage:

- `driver_sampling_is_throttled_independently_of_replanning`: synthetic time
  covers first sampling, no source, import/force replanning before 250 ms, exact
  expiry, and retry throttling after an empty sample. Cache hits preserve the
  timestamp and driver-query counter.
- `reports_and_import_changes_reuse_the_cached_snapshot`: a host-only Vulkan
  callback counts unexpected queries across forced initialization, successive
  import/release changes and repeated summaries. Both extension and heap-size
  fallback paths preserve the sample and update the plan's import accounting.

Rust-only validation uses the requested `impw2` target directory and lld flags,
with `RUSTC_WRAPPER=` to avoid the sandbox's unavailable sccache and
`CC=/usr/bin/false CXX=/usr/bin/false` to disable C/C++ compilation:

```sh
RUSTC_WRAPPER= \
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/impw2-target \
CC=/usr/bin/false CXX=/usr/bin/false \
cargo test --lib --tests
```

The runtime run adds `--no-fail-fast` so known failures do not skip integration
targets. Logs: `/private/tmp/op-s37/impw2-{vulkan,runtime}.log`.

- Vulkan: **273 passed, 19 ignored**, including both new regressions.
- Runtime library: **554 passed, 8 failed, 36 ignored**. Failures are the known
  seven colour-block tests at Vulkan instance creation
  (`ERROR_INCOMPATIBLE_DRIVER`) and
  `vhost::tests::profile_sync_logs_rejections_once`.
- Runtime binary: **6 passed**. All **19 integration suites passed**:
  **365 passed, 238 ignored**. The other known shared-replay/pooling failures
  did not occur in this run.
- `rustfmt --check` on the changed budget module and `git diff --check` pass.
  `/private/tmp/op-s37/impw2-target` was deleted after validation. No C/C++
  compilation, VM, commit, push or stash was performed.

Beads handoff: `bd prime` and `bd show op-yk8` could not open the shared Dolt
database (`openat LOCK: operation not permitted`); this sandbox cannot update
the task. The supervisor must close `op-yk8` after accepting this fix and before
merging this branch. Changes remain uncommitted on `fix/s35-import-windows`.

## op-yk8 review fix

2026-12-09. Addresses part A, P1 of
`/private/tmp/op-s37/s35-yk8-rebase-review.txt`: import-triggered replanning
within the 250 ms query interval reused live usage without charging new windows.

Each cached sample now records the imported bytes present at its driver query.
For live samples, `plan()` adds positive import growth since that baseline to
usage and subtracts it from aggregate free space with saturating arithmetic.
This reduces idle room and pool caps immediately, including when RADV's GTT
heap is already over budget and only its device-local heap reports headroom.
The reported heap budget remains the sampled driver limit. Cache hits preserve
both the sample and its import baseline; only the next permitted query resets
that baseline, avoiding double-counting. Releases do not invent headroom in a
cached live sample. The heap-size fallback continues to account for all current
imports directly. The creation-time sample starts with a zero import baseline,
so imports made by the subsequent capability probe are charged as growth.

Regression coverage:

- `cached_live_import_growth_shrinks_idle_caps_without_another_query` uses
  synthetic time and several successive window increases before 250 ms. With
  512 MiB idle and only 128 MiB free, the buffer cap falls to 128 MiB, reclaiming
  enough storage for the reviewer's incompatible 256 MiB allocation. It also
  checks forced replanning, snapshot renewal, no double charge, exhausted free
  space and conservative release accounting.
- `cached_import_growth_reduces_free_space_across_radv_heaps` charges growth
  against the remaining aggregate headroom despite over-budget GTT usage, and
  checks saturation at `u64::MAX`.
- `reports_and_import_changes_reuse_the_cached_snapshot` additionally checks
  adjusted usage and free space through the actual refresh/report path for
  both live and heap-size fallback samples without a driver query.

Temporarily setting the growth charge to zero makes both new regressions fail
on their usage assertions. The source was restored before full-suite validation.

Rust-only validation in `graphics/vulkan` and `graphics/runtime`:

```sh
RUSTC_WRAPPER= \
RUSTFLAGS='-C link-arg=-fuse-ld=lld' \
RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld' \
CARGO_TARGET_DIR=/private/tmp/op-s37/impw3-target \
CC=/usr/bin/false CXX=/usr/bin/false \
cargo test --lib --tests
```

The runtime command adds `--no-fail-fast` to finish all integration targets
despite known failures. `RUSTC_WRAPPER` is cleared for this sandbox and C/C++
compilers are disabled. Logs are `/private/tmp/op-s37/impw3-budget.log`,
`impw3-negative.log`, `impw3-vulkan.log` and `impw3-runtime.log`.

- Focused budget tests: **20 passed, 1 ignored**. Both new regressions also
  pass in the full Vulkan suite: **275 passed, 19 ignored**.
- Runtime library: **554 passed, 8 failed, 36 ignored**. The failures are the
  known seven colour-block tests at instance creation with
  `ERROR_INCOMPATIBLE_DRIVER` and
  `vhost::tests::profile_sync_logs_rejections_once`.
- Runtime binary: **6 passed**. All **19 integration suites passed**:
  **365 passed, 238 ignored**. No shared-replay or pooling failure occurred.
- `rustfmt --edition 2021 --check` on the changed budget module and
  `git diff --check` pass. `/private/tmp/op-s37/impw3-target` was deleted
  after validation. No C/C++ compilation, C linking, VM, stash, commit or
  push was performed.

Beads handoff: `bd prime` and `bd show op-yk8` still cannot open the shared
Dolt database (`openat LOCK: operation not permitted`), so the task status
could not be updated. The supervisor retains issue closure and merge authority.
Changes remain uncommitted on `fix/s35-import-windows`, based on `12555bca`.

## Owner decision 2026-12-09: fixed 64 MiB windows on RADV

Board pairs (main 43b46487 against main + instancing + this branch) showed a steady cost of about
0.3 ms per Celeste frame. Of that, 0.10 to 0.13 ms is measured: every window is a GTT buffer in
RADV's global BO list, checked on each `vkQueueSubmit`, and 64 MiB windows double Celeste's count
(16 x 256 MiB against 32 x 64 MiB), adding 17 to 19 us per submit. The rest could not be separated
from instancing. Frame rate did not decide it (45.2 against 57.8 fps in one pair, 53.6 against 50.5
in the reversed pair).

An adaptive design (256 MiB windows while the memory plan has room, 64 MiB under pressure, with a
64 MiB retry after a failed 256 MiB window) was written and reviewed (no P1) and is kept on branch
`backup/s35-import-windows-adaptive` (commits a281058a, 074a89b1). The owner chose the simpler fixed
64 MiB grid and accepted the per-submit cost: fewer moving parts (ADR-010), and the stock udmabuf
`size_limit_mb=64` on the Steam Deck works without a module parameter.
