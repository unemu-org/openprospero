# S35 ln19: colour targets that view one slice

2026-12-09. Branch `port/s35-slice-targets` (based on `main` `d7b51819`). No architecture or
ADR files changed. No VMs, private captures in the repository, or Sony bytes.

## Scope cut

2026-12-09. Supervisor decision after review 3
(`/private/tmp/op-s37/s35-slice-review3.txt`), starting at `943bf0f2`.
Part (a), one-slice colour views, is retained: cube faces and mip bases, 2D bank
rotation from `FIRST_SLICE`, slice-stride refusal, and the corresponding tests.
Part (b), the layered GS copy-draw split, moves to a later task. The CPU copy-shader
layer interpreter, slice grouping, ring overlay, layered preflight, associated tests,
and unused authored `draw_copy_layer.s` / `.inc` are removed. A legacy GS draw using
`PA_CL_VS_OUT_CNTL.USE_VTX_RENDER_TARGET_INDX` refuses as `skipped_gs_layer` before
ES/GS execution or ring replay; ordinary VS misc-vector exports keep their existing
refusal. Review-2 MRT attachment validation and its execution tests remain applicable
to the retained colour-target path; its preflight entry point and tests are removed.
Review-1/2 overlay and copy-budget fixes belonged to part (b) and leave with it.

Requirements for that later layered task, from review 3:

- Layer selection must read a cumulative memory view of **all preceding waves' ring
  stores**, including stores a later wave leaves intact. Reading only the current
  wave's transaction assigns primitives to stale layers (`draw_gs.rs:76` at the
  reviewed HEAD); cumulative preflight alone does not repair that selection.
- Different slice VAs can map to the **same physical bytes**. Preserve primitive write
  order across such aliases or reject overlap across all groups before effects.
  Grouping layers `0,1,0` changes overlapping red/green/blue writes into red/blue/green
  (`draw_gs.rs:473` at the reviewed HEAD). Per-group MRT validation is insufficient.
- Retain the earlier reviews' draw-wide interpreter budget and admission checks
  before ring replay, including cumulative imports, launch/shader/pipeline failures
  and every MRT attachment's actual dimensions.

The Little Nightmares **ln20 run never reached the layered path**: its layered draws
were still refused earlier as `skipped_draw_class`. It provides no validation of the
removed split. Future evidence must show that the intended path was actually reached.

The one-slice alias audit compares the existing handlers with current `main`
(`f329cb9f`): `draw_resident.rs`, `draw_mrt.rs` and `textures.rs` have no differences
at the fork point. Resolution changes the selected surface's base/extent/layout;
the same physical-range checks, attachment admission and texture-feedback machinery
then apply. No slice grouping remains. Added CPU regressions cover 1D and 2D views
of slices 1 and 3, exact and partial physical overlap through fragmented MAP aliases,
and a disjoint alias of an unselected parent slice, in faithful and resident modes.
Each compares against an ordinary slice-0 target mapped onto the selected physical
bytes. MRT overlap retains `skipped_mrt_target_overlap`; texture discovery reports
its existing resident dependency, and pending ranges and read barriers match.

### Validation of the retained scope

Ran `cargo test --offline --no-fail-fast` in each requested crate with
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/slices-target`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, and `CXX=/usr/bin/false`:

- Runtime: **529 library passes, 8 failures**, **6 binary-test passes**, and
  **348 integration-test passes**. Every integration suite passes, including
  draws **141**, execution **73**, and GS draws **5** (5 GPU tests ignored).
  The failure-name set matches the prior untouched-HEAD baseline log exactly:
  seven colour-block tests cannot create a Vulkan instance
  (`ERROR_INCOMPATIBLE_DRIVER`), and the existing
  `vhost::tests::profile_sync_logs_rejections_once` assertion fails.
- Vulkan: **241 passed, 16 ignored**. Surface: **21 passed, 2 ignored**.
- Tiling: **25 unit/integration passes, 1 ignored**, plus **1 passing doctest**.
  The initial doctest stalled under rustdoc's default linker and was interrupted;
  rerunning with `RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld'` passed in 0.52 seconds.
- Both new alias tests and the strengthened GS refusal test pass without a Vulkan
  device. The retained one-slice rendering regression remains GPU-ignored; pixel
  rendering was not revalidated in this sandbox.
- Celeste r25/r26: the external `ln16b-captures-main.rs` harness ran on unchanged
  `943bf0f2` before production edits and again after the scope cut. All **14/14 r25**
  modules/key maps (8 frames) and **12/12 r26** modules/key maps (12 frames) are
  byte-identical; compilation-key stability assertions pass. Temporary capture
  hooks were removed before the final suites. No capture bytes entered the tree.
- Touched-file rustfmt checks (`--edition 2021`, `skip_children=true`) and
  `git diff --check` pass. The requested Cargo target directory was deleted.

Evidence is under `/private/tmp/op-s37/`, prefix `s35-scope-cut-`: `runtime.log`,
`vulkan.log`, `tiling.log`, `tiling-doc.log`, `surface.log`, `before.log`, `after.log`,
`capture-compare.log`, `failure-compare.log`, and `fmt.log`; SPIR-V/key artifacts
are in `before/` and `after/`. Existing crate lockfiles were retained.

`bd prime`, `bd show op-xe1.35` and attempted `bd create` could not open the shared
Dolt database (`openat LOCK: operation not permitted`); the workspace gate is also
outside the writable worktree. The later task's requirements are recorded above;
no bead was created, closed or synchronized. No commits, pushes, VMs, or C
compilation/linking. Changes remain uncommitted for supervisor review.

## Evidence

The ln19 run of Little Nightmares (diagnosis `LN19-2026-12-08`, private) refuses about 127
draws per 3D frame as `skipped_target_format_or_blend`. In every kept record the failing
term is the colour view check `t.slices() != (0, 1)`, not the format or the blend:

- single RGBA16F target (`CB_COLOR0_INFO` 0x40730, `ATTRIB` 0x1ad = slot 13, 1D thin),
  `CB_COLOR0_VIEW` 0x2001, 0x4002, 0x6003, 0x8004, 0xa005: faces 1-5 of a 128x128 cube, at
  four mip sizes. The mip is chosen by `CB_COLOR0_BASE`/`PITCH`/`SLICE` per mip (bases
  0x8a17000, 0x8a18400, 0x8a19580, ...); face 0 already passed.
- two RGBA16F targets (`ATTRIB` 0x1ce = slot 14, 2D thin, 128x64 per slice) with view
  0x7e000 (slices 0..63), drawn by an ES/GS draw with 64 instances and
  `PA_CL_VS_OUT_CNTL` 0x1240000 (USE_VTX_RENDER_TARGET_INDX, VS_OUT_MISC_VEC_ENA,
  VS_OUT_MISC_SIDE_BUS_ENA): layered rendering with the slice chosen per primitive. One
  more draw uses a 32-slice R8G8B8A8 target the same way.

## What the hardware does

| Rule | Source |
| --- | --- |
| GFX6-8 CB: `CB_COLOR*_BASE` is the base of the level (`va + level offset`), `VIEW` holds the first and last layer; the CB addresses slice `SLICE_START + n` of that surface | Mesa `ac_descriptors.c` `ac_init_gfx6_cb_surface` (`cb_color_view = SLICE_START(first_layer) \| SLICE_MAX(last_layer)`, `cb_color_base += level_info->offset_256B`) |
| Linear and 1D slices: slice `s` is `s * sliceBytes` from slice 0 | AddrLib `ComputeSurfaceAddrFromCoordLinear` / `ComputeSurfaceAddrFromCoordMicroTiled`, restated in `opgpu-tiling` `Layout::offset` |
| 2D slices: the same stride plus a per-slice bank rotation `(banks/2 - 1) * slice` | AddrLib `ComputeBankFromCoord`; `opgpu-tiling` test `macro2d_slices_are_a_stride_plus_a_bank_rotation` |
| The render-target array index is `POS1.z` (the misc vector: point size, edge flag, layer, viewport index) as an integer on GFX6-8 | Mesa `ac_nir_prerast_utils.c` `ac_nir_export_position` (`vec[2] = LAYER`; GFX9+ packs the viewport into `z`) |
| `USE_VTX_RENDER_TARGET_INDX`, `VS_OUT_MISC_VEC_ENA`, `VS_OUT_MISC_SIDE_BUS_ENA` are what a shader that writes only the layer sets | radv `radv_shader.c` (`pa_cl_vs_out_cntl`), radeonsi `si_state_shaders.cpp` |

All Mesa references are the read-only oracle `~/src/orbis-ports/mesa-ps4` at `fbae286fd75`.

## What is implemented

**Slice views (`opgpu-tiling`).** `Layout::slice_view(first)` returns the byte distance of
slice `first` and a layout that addresses slices `first..` as slices `0..`. Linear and 1D
views are the same layout; a 2D view carries `first_slice`, from which the bank rotation
counts. It returns `None` when one channel's 2D slice stride is not a whole 256-byte pipe
interleave, because the distance would then carry into the pipe/bank bits. Tests compare
every element of every slot, element size and three extents against the parent layout, and
compare bulk tile/detile (including the two Little Nightmares shapes) slice by slice.

**GPU transfers (`opgpu-vulkan`).** `tiling.comp` gets specialization constant 20,
`FIRST_SLICE`, added to the slice in both bank-rotation expressions. The transfer key holds
`first_slice % banks` (at most 16 variants); a non-2D layout with a first slice is refused.
`tiling.spv` was rebuilt with `graphics/tools/compile-tiling-shader.sh`; `publish.spv` is
unchanged. The randomized CPU address model and the GPU transfer differentials now include
slice-view plans.

**Colour targets (`opgpu-surface`, runtime).** `resolve::color_target` resolves the slices
of the view from the first: `base` is the first slice's address and `levels[0].layout` its
slice view, so every consumer (draw, MRT, residency, aliasing, publication) handles a
one-slice view exactly as slice 0 of its own surface. When the view is not slice 0 alone,
the CB slice stride (`SLICE.TILE_MAX`) must equal the layout's slice size, otherwise
`Refusal::SliceView`. The draw gate (`colour::slice_refusal`, used by the single-target
and MRT gates and the inventory) admits one slice, refuses an unresolvable one as
`skipped_target_slice_layout`, and refuses several slices as
`skipped_target_slice_view` (these used to be `skipped_target_format_or_blend`). A CMASK
fast-clear target with a non-zero first slice keeps `skipped_cmask_slices`; depth targets
are unchanged.

**Layered GS refusal (`draw_gs.rs`).** Legacy GS draws that use
`PA_CL_VS_OUT_CNTL.USE_VTX_RENDER_TARGET_INDX` return `skipped_gs_layer` before
running the ES/GS. There is no copy-shader layer read, slice grouping or preflight.

## Tests

- `graphics/tiling/tests/slices.rs`: per-element and bulk equality of slice views with the
  parent surface; composition of views.
- `graphics/surface/tests/slice_views.rs`: Little Nightmares 1D cube faces 1-5 at four
  mip bases are the slice stride on from `BASE`; 2D views keep the bank rotation (one and
  several slices); a CB slice stride the layout does not have is refused.
- `graphics/vulkan/src/tiling_throughput_tests.rs`: slice-view plans in the fast-path
  address proof and the GPU transfer differentials.
- `graphics/runtime/tests/gs_draws.rs`:
  - `one_slice_views_render_like_slice_zero` (GPU): plain draws into slices 1 and 3 of a 1D
    and a 2D RGBA8 surface equal the same draw into slice 0, element by element through the
    parent layout, and leave the other slices untouched (faithful and resident). With the
    kernel's rotation disabled this test fails on the 2D surface.
  - `slice_views_are_admitted_or_refused_by_name` and
    `copy_draw_refusals_are_named_and_leave_memory_untouched`: CPU only. Layer-index
    GS draws, including the full layer-only register combination with a multi-slice
    view, refuse as `skipped_gs_layer` with targets/rings untouched in both modes.
- `graphics/runtime/src/draw_host_tests.rs`: one-slice MRT and texture alias
  regressions described in the scope-cut audit above.
- `graphics/vulkan/src/lifetime_tests.rs`: retained review-2 execution checks reject
  invalid MRT dimensions, slots, formats, blend states and uploads before device work.

## Original validation before the scope cut (Mac, MoltenVK, `-fuse-ld=lld`)

- `graphics/runtime` `cargo test --no-fail-fast`: everything passes except the known
  `vhost::tests::profile_sync_logs_rejections_once`.
- `--include-ignored` on MoltenVK: `gs_draws` 12/12, `mrt` 9/9, `colour_formats` 18/18.
  `draws` 318/332: the 14 failures are the private benchmarks and audits (need private
  captures) and resident/pooling allocation-accounting tests that also fail at the fork point
  in the same run. Three of them passed on the fork point in a smaller filtered run; each
  passes alone on both trees, so they depend on test order, not on this change.
- `opgpu-tiling`, `opgpu-surface` and `opgpu-vulkan` tests, and the vulkan tiling GPU
  differentials with `--include-ignored`.
- Celeste r25/r26 capture walk (20 frames, 26 distinct programs): SPIR-V and specialization
  keys are byte-identical between the fork point and this branch.

## Open points

- Future layered work still needs console evidence for whether the CB clamps or drops
  an index outside the view; layered draws remain refused in this scope.
- The cube faces are then sampled by pixel shaders that use `image_sample_l` without DA
  (`skipped_shader_compile`), and `ShaderClear` stores to cube mips with `BASE_LEVEL > 0`;
  both stay refused (separate units in the ln19 diagnosis).

## Review 1 fix (historical layered implementation)

The scope cut above supersedes this implementation record. Removed preflight,
overlay and copy-interpreter code is described here only as review history.

2026-12-09. Addresses both part A P1 findings in
`/private/tmp/op-s37/s35-slice-depth-review1.txt`, on `port/s35-slice-targets`, unchanged
HEAD `91afaa2a`. No commits, pushes, VMs, or C compilation/linking.

Implementation:

- `gs.rs`: `CopyLayers` now owns a draw-wide allowance of **1,048,576 CPU wave
  instructions**. Successful interpreter runs subtract their actual instruction count;
  subsequent 64-vertex chunks and subsequent GS waves receive only the remainder.
  Exhaustion retains `skipped_gs_layer_copy_budget`. The allowance is created once per
  draw, independently of the existing combined ES/GS instruction budget.
- `draw_gs.rs`: build and admit every copy group before replaying any ring store.
  The first pass checks state, target resolution, MRT extent/physical overlap and
  geometry budgets for every group across every wave. Slice register snapshots are
  shared across waves, and derived draw states are temporary, so planning does not
  retain a full register bank and draw state per group.
- A second pass uses the ordinary draw preparation path for every group, including
  shader translation, mirror/launch budgets, host capabilities and pipeline compilation.
  A private ring overlay forwards physical aliases and overlapping stores in order;
  imports and generation certificates cannot bypass its journal. Preflight stops before
  the draw call, refuses guest writes, and drops clean attachment LOADs and upload
  certificates afterwards. Ring replay and rendering start only after all groups pass.
- `opgpu-vulkan::Vk::preflight_draw` uses the ordinary pipeline cache and fallback
  compiler with a compatible render pass, without recording or submitting a draw.
  No shader compiler, specialization-key or pipeline-key inputs changed. Ordinary
  VS/PS draws continue through execution directly.

This preflights admission decisions. Data-dependent GPU shader faults and device or
execution failures still use the existing immediate-draw error handling; this is not
whole-draw rollback of GPU execution.

Regression coverage:

- Exact copy-budget boundary, exhaustion within one call, exhaustion across calls
  representing successive GS waves, and empty input after exhaustion.
- Authored terminating scalar loops that each fit the old per-wave cap but exhaust
  the shared cap in a later copy chunk or a later GS wave. Both faithful and resident
  modes refuse before any target or ES/GS ring byte changes.
- The review's two-target overlap: `(base, stride)` of `(B, 16 KiB)` and
  `(B - 32 KiB, 32 KiB)`. Slice 0 is disjoint; slice 1 overlaps. The bad slice follows
  the good group in either the same GS wave or the next wave. Both modes refuse as
  `skipped_mrt_target_overlap`, with the complete target allocation and both rings
  untouched and zero GPU draw attempts. These regressions need no Vulkan device.
- Private-overlay forwarding across MAP fragments and physical aliases, last-store
  precedence, and refusal of guest writes.
- Typed mock Vulkan callbacks admit one group and reject a later graphics pipeline
  compilation, for single-target and MRT layouts. They assert zero recorded draw
  commands, command buffers and queue submissions.

Validation uses `rtk cargo test --offline`, `RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/s35-slice-review1-target`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, and `CXX=/usr/bin/false`:

- Full runtime `--no-fail-fast`: **529 library passes, 8 failures**, every integration
  suite passes (including draws 141, execution 73 and GS draws 8). The temporary ignored
  capture hook was present for this run and was subsequently removed.
- An untouched HEAD archive tested separately has **527 library passes and the same
  8 failures**: seven color-block tests fail at Vulkan instance creation, and
  `vhost::tests::profile_sync_logs_rejections_once` has its existing assertion failure.
  The failure-name sets were compared automatically and match exactly.
- Final runtime `--lib gs::`: **17 passed**. Final `--test gs_draws`: **8 passed,
  6 ignored**. Full Vulkan `--lib --no-fail-fast`: **240 passed, 16 ignored**,
  including the new pipeline-preflight regression.
- Host GPU GS tests were attempted, including with the installed MoltenVK ICD selected;
  they stop at `create instance: ERROR_INCOMPATIBLE_DRIVER`. Rendering remains
  unverified in this sandbox. The existing unused `import_gpu` warning remains.
- Touched-file rustfmt checks (`skip_children=true`) and `git diff --check` pass.

Celeste r25/r26: the external `/private/tmp/op-s37/ln16b-captures-main.rs` harness and
capture-walk method from `S35-LN14-SMALL-HANDOFF.md` compiled untouched HEAD before
production edits, then the patched compiler with the same options. The comparison is
**14/14 r25 modules and key maps** (8 frames) and **12/12 r26 modules and key maps**
(12 frames), all byte-identical. The harness also asserts unchanged actual compilation
keys across compilation. No private captures, shader bytes or disassembly were added
to the repository; the temporary capture hook was removed.

Evidence is under `/private/tmp/op-s37/`, prefix `s35-slice-review1-`: `runtime.log`,
`baseline-lib.log`, `failure-compare.log`, `gs-unit-final.log`, `gs-final.log`,
`pipeline.log`, `vulkan.log`, `before.log`, `after.log`, `capture-compare.log` and
`fmt.log`; SPIR-V/key artifacts are in the matching `before` and `after` directories.
The private Cargo target directory and temporary baseline source archive were deleted
at handoff. The pre-existing crate lockfiles were retained.

Beads remains unavailable: `bd prime`, `bd search S35` and attempted `bd create` report
`openat LOCK: operation not permitted` on the shared store, with the workspace gate
outside the writable worktree. No bead was closed or synchronized. Changes remain
uncommitted for supervisor review.

## Review 2 fix (historical layered implementation)

The scope cut above removes the overlay/preflight work below. Ordinary MRT
attachment validation and its execution regressions remain.

2026-12-09. Addresses P1 and P2 in `/private/tmp/op-s37/s35-slice-review2.txt`, on
`port/s35-slice-targets`, unchanged HEAD `521c55a9`. No commits, pushes, VMs, or C
compilation/linking.

- **P1, preflight imports and memory view:** `RingOverlay` forwards `shared_region`
  for physical ranges disjoint from its private journal. Overlapping ranges, including
  MAP aliases, still read the journal through the copied mirror. `shared_regions`
  retains the backing's file owners and describes its importable ranges with the
  journal bytes excluded. This keeps host import admission enabled for large mappings
  and changes both mirror and assembled-import cache keys when the excluded ranges
  change; execution restores the backing's original table. An empty overlay preserves
  that table exactly. Generation certificates remain disabled, and direct guest-store
  capabilities are explicitly refused. Preflight now accumulates earlier waves'
  journals, matching execution when a later wave leaves some earlier ring bytes intact.
- **P2, MRT attachment admission:** Vulkan preflight and `draw_mrt` now call the same
  `validate_mrt_attachments` helper before pipeline preparation or attachment allocation.
  The existing validation is shared in full: attachment slots, independent blending,
  colour capabilities, each image's extent, transfer plans, upload lengths, and depth
  attachment admission. A framebuffer/scissor within device limits cannot hide an
  oversized colour attachment until after ring replay.

Regressions (all run without a Vulkan driver):

- The import overlay test checks exact excluded physical ranges, original file
  ownership/offsets for unaffected probes, boundary overlaps, cache-key changes,
  unchanged tables for empty overlays, refusal of direct writes and generation proofs,
  and last-store precedence through aliases across successive wave journals.
- The full-MAP mirror regression uses **512 MiB** of readable mappings, the selection
  needed by terminating shader loops. A headless BDA oracle exercises the real mirror
  layout, import admission and copy-budget accounting through the overlay: only the
  journal page and its VA alias copy (**8 KiB**); the other pages remain imported.
- Typed mock Vulkan callbacks verify that preflight and execution both reject targets
  of **128x128 and 128x32768** with a **16384** image-dimension limit and a **128x128**
  framebuffer/scissor. Oversized width and undersized width/height are also checked.
  Every case rejects before any device allocation, pipeline creation, command recording
  or submission. Further cases check identical slot, format, blend and upload refusals.
  The existing later-pipeline-failure regression still passes for single-target and MRT
  groups with real render-pass and pipeline-cache preparation.

Validation used `RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/slices-target`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, and `CXX=/usr/bin/false`:

- `cargo test --offline --no-fail-fast` in `graphics/runtime`: **531 library passes,
  8 failures**, **6 binary-test passes**, and **351 integration-test passes**. Every
  integration suite passes, including draws **141**, execution **73**, and GS draws
  **8**. An untouched HEAD library run has **529 passes and the identical 8 failures**:
  seven colour-block tests cannot create a Vulkan instance (`ERROR_INCOMPATIBLE_DRIVER`),
  and `vhost::tests::profile_sync_logs_rejections_once` has its existing assertion
  failure. Failure-name sets were compared automatically and match exactly.
- `cargo test --offline --no-fail-fast` in `graphics/vulkan`: **242 passed, 16 ignored**.
- Focused overlay and pipeline-preflight runs: **3 passed each**. Touched-file rustfmt
  checks (`skip_children=true`) and `git diff --check` pass.
- Celeste r25/r26: the external `ln16b-captures-main.rs` harness ran before production
  edits and after both fixes, using the same options. All **14/14 r25** modules and key
  maps (8 frames) and **12/12 r26** modules and key maps (12 frames) are byte-identical.
  No private capture bytes or disassembly were added to the repository; the temporary
  capture hook was removed before the final full-suite runs.

Evidence is under `/private/tmp/op-s37/`, prefix `s35-slice-review2-`: `baseline-lib.log`,
`runtime.log`, `vulkan.log`, `overlay.log`, `mrt.log`, `failure-compare.log`, `before.log`,
`after.log`, and `capture-compare.log`, with capture artifacts in `before/` and `after/`.
The requested `/private/tmp/op-s37/slices-target` Cargo target directory was deleted
at handoff. Existing crate lockfiles were retained.

Beads remains unavailable: `bd prime`, `bd list` and attempted `bd create` report
`openat LOCK: operation not permitted` on the shared store; the workspace gate is
outside the writable worktree. No bead was closed or synchronized. Changes remain
uncommitted for supervisor review.


## Review 4 fix

2026-12-09. Addresses the P1 in `/private/tmp/op-s37/s35-slice-review4.txt`, on
`port/s35-slice-targets`, unchanged HEAD `4fbd78cb`.

`native_texture_plan_compatible` now requires equal `Layout::first_slice` in
addition to the existing surface, geometry, micro-order and extent checks. A
retained 128x64 slot-14 RGBA8 target viewing slice 1 cannot directly supply a
texture at `B + 32768`: their relative `(0,0)` offsets are **14336 and 0**.
The ordinary tiled publication/conversion path preserves those distinct
interpretations. Different first-slice values conservatively use that fallback,
even when their bank rotations repeat modulo the bank count. Linear and 1D
slice views retain first-slice zero and their existing native sampling admission.

Consumer audit:

| Consumer | How first-slice identity is preserved |
| --- | --- |
| Native texture compatibility and binding (`guest_surface.rs`, `texture.rs`) | Both admission and binding call the corrected helper. Runtime `published_texture_data` declines the optimization on mismatch. |
| Live colour residency, retained entries and published-colour reattachment (`draw.rs`, `draw_resident.rs`) | `Resident::reusable` compares the complete `Resolved`, whose `Level` and `Layout` equality include `first_slice`. Published-colour reuse calls the same predicate. |
| Depth residency/projection and native attachment LOAD | Depth keys retain complete resolved Z/S8 layouts even when normalizing their VA bases; `validate_native_plan` compares complete layouts. Depth resolution itself still uses slice zero. |
| Vulkan target cache (`target_cache.rs`, `load_target_data`) | The key describes native storage only. Every LOAD records the incoming transfer plan, including on an active storage hit; idle storage discards content initialization. |
| GPU transfer/conversion pipeline keys (`tiling.rs`) | Key element 19 contains `first_slice % banks`; specialization constant 20 applies it in both shader address paths. Texture detiling uses the same transfer dispatcher. |
| Publication (`draw.rs`, `draw_mrt.rs`, `guest_surface.rs`) | CPU publication tiles with the resolved level layout. Native snapshots retain the full producer plan; deferred conversion clones it. The final CPU-wins byte merge operates on already tiled bytes. |
| MRT overlap, texture feedback, source selection and pending/read barriers | These compare physical spans from the selected surface's resolved base and byte count. Bank rotation permutes bytes within that range; it does not change overlap. The earlier fragmented-MAP and partial/disjoint alias regressions remain applicable. Span compatibility alone does not establish native pixel equivalence. |
| Texture caches and software image addressing | Resource identity includes descriptor words; retained native views additionally require the immutable producer token and native/conversion mode. T# resolution constructs ordinary slice-zero layouts; software addressing plans are built only from those private admitted resources. Host texture detiling uses each full level layout. |
| Scanout and metadata | Scanout resolves its own registration layout. CMASK nonzero-slice clears remain refused; HTILE is depth-only. Neither reconstructs a sliced colour layout from partial identity fields. |

Regressions added:

- Native sampling checks slot 8/13/14 views of slices 1 and 3 in both source/view
  directions, the exact review offsets, matching-view admission, and CPU tiled
  publication followed by texture-layout detiling. Distinct per-pixel values
  demonstrate why direct native pixels are incorrect for the rotated alias.
- Typed mock Vulkan callbacks verify public native compatibility and binding
  rejection, full-layout attachment validation, the retained publication plan and
  its transfer key, and two same-sized LOADs reusing image storage while retaining
  their distinct layouts. No Vulkan loader or GPU is needed.
- A runtime residency test holds VA, byte range, view metadata and dimensions
  fixed and changes only bank rotation; reuse is refused with deferred mode both
  off and on.
- Removing only the new first-slice comparison makes both new Vulkan tests fail;
  restoring it passes all four native sampling contract tests.

Celeste r25/r26 capture walks ran on untouched HEAD before production edits and
again after the fix. All **14/14 r25** modules and key maps (8 frames) and
**12/12 r26** modules and key maps (12 frames) are byte-identical. Compilation-key
stability assertions pass. The external harness and artifacts stay under
`/private/tmp/op-s37/`; the temporary capture hook was removed before the final
crate suites. No capture bytes or disassembly entered the repository.

Validation used `cargo test --offline --no-fail-fast` in each of the four requested
crates, with `RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/slices-target`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, and `CXX=/usr/bin/false`:

- Runtime: **530 library passes, 8 failures**, **6 binary-test passes**, and
  **348 integration-test passes**. Every integration suite passes. The failure-name
  set matches the prior untouched-HEAD baseline
  (`s35-slice-review2-baseline-lib.log`) exactly: seven colour-block tests cannot
  create a Vulkan instance (`ERROR_INCOMPATIBLE_DRIVER`), and the existing
  `vhost::tests::profile_sync_logs_rejections_once` assertion fails.
- Vulkan: **243 passed, 16 ignored**. Tiling: **25 unit/integration passes,
  1 ignored**, plus **1 passing doctest**. Surface: **21 passed, 2 ignored**.
- All three new regressions pass in the full suites. GPU pixel execution remains
  unverified here; GPU tests retain their existing ignored status. The new
  publication/cache regression uses typed mock Vulkan callbacks and the sampling
  differential uses the CPU tiling oracle.
- Touched-file rustfmt checks (`--edition 2021`, `skip_children=true`) and
  `git diff --check` pass. The requested Cargo target directory was deleted.

Evidence is under `/private/tmp/op-s37/`, prefix `s35-slice-review4-`:
`runtime.log`, `vulkan.log`, `tiling.log`, `surface.log`, `native.log`,
`negative.log`, `before.log`, `after.log`, `capture-compare.log`,
`failure-compare.log`, and `fmt.log`; SPIR-V/key artifacts are in `before/` and
`after/`. Existing crate lockfiles were retained.

Beads remains unavailable: `bd prime`, `bd search S35`, and attempted `bd create`
cannot open the shared Dolt database (`openat LOCK: operation not permitted`);
the workspace gate is also outside the writable worktree. No bead was created,
closed or synchronized. No commits, pushes, VMs, or C compilation/linking.
Changes remain uncommitted for supervisor review.
