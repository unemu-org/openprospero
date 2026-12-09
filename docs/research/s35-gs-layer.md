# S35: layered GS copy draws (render-target index from POS1.z)

2026-12-09. Branch `port/s35-gs-layer` (based on `main` `b006df2a`), bead op-5kd. No
architecture or ADR files changed. No VMs or board sessions were started, and no private
captures or Sony bytes are in the repository.

## Problem

Little Nightmares run ln24 refused 15,045 draws as `skipped_gs_layer`, about 24 per frame.
These are legacy GS draws (ES, GS, VS copy shader) that set
`PA_CL_VS_OUT_CNTL.USE_VTX_RENDER_TARGET_INDX`. Before this change they were refused
before the ES or GS ran (scope cut in `s35-slice-targets.md`, review 3).

## How the title selects the layer

GCN (GFX6-8) takes the render-target array index from the misc vector, which is the
Z component of POS1. The index is read as an integer:

- Mesa `ac_nir_prerast_utils.c`, `ac_nir_export_position`: on GFX6-8 it puts the
  layer in `vec[2]` of the misc export. GFX9 and later also pack the viewport index
  into that vector.
- radv `radv_shader.c` sets `USE_VTX_RENDER_TARGET_INDX | VS_OUT_MISC_VEC_ENA |
  VS_OUT_MISC_SIDE_BUS_ENA` when a shader writes the layer and nothing else from the
  misc vector.
- The CB adds the index to `CB_COLORn_VIEW.SLICE_START`.

The ln24 refusal records (`opgpu-backend.log`, 153 deduplicated lines, five distinct
register states) all have the same shape:

- `PA_CL_VS_OUT_CNTL` is `0x1240000`: bits 18, 21 and 24, exactly the radv layer-only
  combination.
- `SPI_SHADER_POS_FORMAT` is `0x44`: POS0 and POS1 are 4COMP.
- `VGT_SHADER_STAGES_EN` is `0xb0` and `VGT_GS_MODE` is `0x180033`. The GS output is a
  triangle strip with at most 3 vertices (`VGT_GS_MAX_VERT_OUT` 3).
- The input is `DRAW_INDEX_AUTO` with 4 vertices as a strip, and 64 or 32 instances.
- There is no depth target (`DB_Z_INFO` format 0).
- Variant A has 64 instances and two RGBA16F targets. Each target is 2D-thin (tile
  index 14) with 128 x 64 per slice and `CB_COLORn_VIEW` `0x7e000`, which is slices
  0..63.
- Variant B has 32 instances and one target, with view slices 0..31.

The draw is a 64^3 (or 32^3) volume texture written one slice per instance. This is very
probably the UE4 translucency lighting volume. Each instance is a quad, and the GS emits
its two triangles with the instance id as the layer on every vertex. The targets need
2D-array slice views only: no cube faces and no 3D (thick) tiling.

The run did not capture shader binaries. The claim that the layer is uniform per
primitive and inside the view comes from the register state and the UE4 pattern, not
from disassembly. The CPU check below verifies it at run time, so an unexpected shader
refuses by name instead of rendering wrongly.

## Design

The copy draws of a layered GS draw take the immediate MRT route, with array attachments
over the targets' views, and the copy VS writes `Layer`. One host draw per GS wave keeps
primitive order across layers, because the rasterizer orders the primitives itself.

1. **Admission** (`draw.rs` `validate_state_route`, `layered_vs_out_cntl`):
   - `PA_CL_VS_OUT_CNTL` must be exactly bits 18 and 21, optionally with bit 24.
   - Any other misc-vector or clip/cull use keeps `skipped_PA_CL_VS_OUT_CNTL_exports`.
   - POS1 must be 4COMP.
   - The draw takes the MRT admission even with one target.
   - Multi-slice views are admitted when they resolve
     (`colour::layered_slice_refusal`).
2. **Static layered checks** (`draw_gs.rs` `layer_limit`, before any CPU wave):
   - No depth target.
   - At most four PS inputs, so the direct VS route writes `Layer` and the
     stored-corner prepass is not used.
   - The layer limit is the smallest slice count over the attached views.
3. **Layer pre-pass** (`draw_gs.rs` `check_layers`, `gs.rs` `CopyLayers`), after all
   ES/GS waves and before any ring replay:
   - One journal (`compute::Transaction`, never committed) takes every wave's stores
     in order. The title's copy shader then runs on the CPU wave interpreter for each
     wave's distinct vertex ids, so it reads the bytes the host copy draw for that wave
     will read: guest memory after the flush, plus the stores of waves 1..k. This is the
     review-3 cumulative view.
   - POS1.z is collected per vertex. The export must be uncompressed with Z enabled,
     and there must be exactly one per lane.
   - Every triangle must have one layer, below the limit.
   - The copy shader may not store. It may not read the targets, which earlier copy
     draws of the same GS draw write.
   - All slices of all targets must be on distinct backing bytes, which excludes
     physical aliases between slices.
   - The host must support `Layer` and the slice count.
   - The pre-pass has a draw-wide budget (4,000,000 copy-shader instructions plus the
     journal's I/O and dirty-byte budgets) and refuses by name when it runs out.
4. **SPIR-V** (`shader.rs`):
   - `GraphicsAbi::with_layer(true)`, for the VS only, declares
     `OpExtension "SPV_EXT_shader_viewport_index_layer"`,
     `Capability ShaderViewportIndexLayerEXT` and an `i32` output decorated
     `BuiltIn Layer`.
   - `exp pos1` stores the bitcast Z to that output under the export's lane mask.
   - The cached and stored-corner vertex routes refuse.
   - The compilation key gains `LayerOutput`, which hashes nothing when false, the same
     pattern as `StoredCorners`.
5. **Vulkan** (`vulkan/src/mrt.rs`, `lib.rs`):
   - `VK_EXT_shader_viewport_index_layer` is enabled when the device lists it. The
     instance is Vulkan 1.1, so the 1.2 `shaderOutputLayer` feature is not used.
   - `MrtAttachment.layers` is new. An attachment with more than one layer gets a
     private 2D-array image with a `TYPE_2D_ARRAY` view, layer-wide barriers and copy
     regions, and the framebuffer gets that many layers.
   - Validation requires the transfer plan's slice count to equal `layers`, layers to
     stay within `maxImageArrayLayers` and `maxFramebufferLayers`, and no depth
     attachment.
   - One layer keeps the existing image, barrier and copy calls.
6. **Load and publication** (`draw_mrt.rs`, `draw.rs` `publish_target`): LOAD,
   detile and tile cover every slice of the view, as `resolve::color_target` already
   lays them out.

Host support, from `vulkaninfo`:

- Mac (MoltenVK, Apple M5 Pro, API 1.4.357): extension rev 1, `shaderOutputLayer`
  true, `maxFramebufferLayers` 2048.
- BC-250 (RADV GFX1013, API 1.4.363): extension rev 1, `shaderOutputLayer` true,
  `maxFramebufferLayers` 1024.

## Exactness

- **Layer value.** The host `Layer` is the same POS1.z dword that GCN reads as the
  index. The CPU pre-pass runs the same program over the same bytes, so the value
  checked is the value the host draw writes.
- **Slice mapping.** The host layer L lands in array layer L of an image that is
  loaded from, and published to, view slices `SLICE_START..=SLICE_MAX`. That is slice
  `SLICE_START + L`, as on GCN.
- **Primitive order.** There is one host draw per GS wave into all layers at once.
  Waves run in order, with a flush between them, as before. Slices cannot alias, so
  publication order between slices does not matter.
- **Undefined cases are refused, not guessed:**
  - Vulkan makes every layer undefined for `Layer >= framebuffer layers`. No Mesa
    source establishes whether the CB clamps or drops an index past `SLICE_MAX`.
    Both refuse as `skipped_gs_layer_range`.
  - Vulkan requires one `Layer` value per primitive, and GCN's choice for mixed
    values is not established. This refuses as `skipped_gs_layer_varying`.
- **Memory.** The layered refusals in the table happen before the first ring replay,
  so guest memory stays untouched. The host capability checks run before the replay
  too. There are two exceptions:
  - the debug flags that force the vertex prepass;
  - the generic MRT and pipeline refusals inside `run` (attachment formats, blend).
  Those can still refuse after the first wave's replay. This is unchanged from every
  GS copy draw before this change.

## Named refusals

| Name | Cause |
| --- | --- |
| `skipped_PA_CL_VS_OUT_CNTL_exports` | other misc-vector or clip/cull bits with the layer |
| `skipped_gs_layer_pos_format` | POS1 not 4COMP |
| `skipped_gs_layer_depth` | layered draw with a depth target |
| `skipped_gs_layer_vertex_route` | more than four PS inputs, 4096 or more vertices in a wave, or a forced prepass |
| `skipped_target_slice_layout` | a view whose slices do not resolve |
| `skipped_gs_layer_copy_shader` | copy shader not admitted for the CPU run (detail is logged) |
| `skipped_gs_layer_copy_store` | copy shader stores to memory |
| `skipped_gs_layer_copy_budget` | copy-shader instruction budget exhausted |
| `skipped_gs_layer_copy_interpreter` | interpreter error (detail is logged) |
| `skipped_gs_layer_overlay_budget` | journal I/O, dirty-byte or read-record budget exhausted |
| `skipped_gs_layer_export` | POS1 compressed or without Z |
| `skipped_gs_layer_export_count` | two POS1 exports for one lane |
| `skipped_gs_layer_missing` | a vertex without POS1 |
| `skipped_gs_layer_varying` | one triangle with mixed layers |
| `skipped_gs_layer_range` | a layer at or past the smallest view's slice count |
| `skipped_mrt_target_overlap` | slices or targets sharing backing bytes |
| `skipped_gs_layer_copy_reads_target` | copy shader reads a target |
| `skipped_host_shader_output_layer` | host lacks `VK_EXT_shader_viewport_index_layer` |
| `skipped_host_colour_attachment_layers` | more slices than the host's layer limits |

## Tests

- `runtime/tests/gs_draws.rs`:
  - `layered_copy_refusals_are_named_and_leave_memory_untouched` covers range (past
    the view, and a one-slice view), varying, POS1 format, POS1 without Z and the
    vertex route. Each case runs in Faithful and Resident mode, and guest memory must
    stay unchanged.
  - The existing copy-draw refusal test now expects `skipped_gs_layer_missing` and
    `skipped_PA_CL_VS_OUT_CNTL_exports`.
  - `layered_copy_shader_validates_and_keeps_other_modules`:
    - The flag off gives the same SPIR-V words as before.
    - The layered VS passes `spirv-val --target-env vulkan1.1` and carries
      `BuiltIn Layer`.
    - The PS is unchanged.
  - `layered_copy_draw_writes_each_primitive_to_its_layer` (ignored, needs host
    Vulkan):
    - One GS draw writes 70 triangles over two GS waves into layers `i % 3` of a
      four-slice view, on tile modes 13 and 14, in both GPU modes.
    - Each slice must match a plain single-slice draw of its own triangles, and slice 3
      must stay untouched.
    - It passes on MoltenVK. With `with_layer` forced off it fails, so it detects a
      missing `Layer`.
- `runtime/src/gs_tests.rs`, `primitive_layers_are_uniform_and_inside_the_view`: the
  per-triangle layer check.
- `runtime/src/draw_host_tests.rs`: `LayerOutput(false)` hashes nothing, and
  `LayerOutput(true)` changes the hash.
- No dedicated test exists for the slice-alias refusal or for
  `skipped_gs_layer_copy_reads_target`. Both need MAP aliasing in the fixture.

## Celeste

The ln16b capture harness (method in the S35 LN14 handoff) ran on the base and on this
branch. It produced 52 SPIR-V and key files: r25 has 8 frames and 14 distinct modules,
r26 has 12 frames and 12 distinct modules. Every file is byte-identical between the two
runs.

On Celeste's path, the only per-draw cost is a few boolean tests: `gs_layered` in
`run`, the `with_layer` flag, and the `layered` argument of the validation.

## Not verified

- No LN run on the board: this branch has not reached the layered path in a title yet.
  The next LN run must show these draws executed, not refused earlier.
- RADV support is taken from `vulkaninfo` only. The GPU test ran on MoltenVK.
