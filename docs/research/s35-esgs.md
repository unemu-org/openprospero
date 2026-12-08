# S35 batches 13-15: legacy geometry shaders (ES -> GS -> copy VS)

2026-12-08. Target implementation on `port/s35-esgs` (based on `port/s35-compute-launch`).
No architecture or ADR files changed. No commits, merges, pushes, VMs, private captures or
Sony bytes.

Batches 13 (ES execution) and 14 (GS execution) run on the CPU wave interpreter in
`graphics/runtime/src/gs.rs`. Batch 15 draws each GS wave's output with the title's VS copy
shader through the ordinary VS/PS draw path (`graphics/runtime/src/draw_gs.rs`). Authored
point-to-quad and triangle-passthrough GS draws render on MoltenVK identically to the same
triangles drawn by a plain VS, in faithful and resident modes. Draws without extra stages
pay one `VGT_SHADER_STAGES_EN != 0` test in `DrawEngine::execute_inner` (moved there from
`run_inner`) and one empty-`Option` test where the draw's vertex list is prepared.

## Evidence

Little Nightmares issues draws with `VGT_SHADER_STAGES_EN = 0xb0` (ES real, GS on, VS copy
shader) and `VGT_GS_MODE = 0x180033` (`GS_SCENARIO_G`, `CUT_MODE` 128, ES and GS write
optimization), writing two RGBA16F colour targets. Until this change they were refused as
`skipped_graphics_stage`.

## Sources

Rules come from Mesa (read-only oracle `~/src/orbis-ports/mesa-ps4`, `fbae286fd75`), the AMD
Sea Islands register reference and the Sea Islands ISA. unemups4 was read as unreviewed
reference only (ADR-008); it is not a build dependency and no code was ported from it.

| Rule | Source |
| --- | --- |
| Stage fields of `VGT_SHADER_STAGES_EN` (ES_EN 2 = real, VS_EN 2 = copy shader) | register reference, radeonsi `si_get_vs_out_cntl`/`si_emit_vgt_shader_config` |
| `VGT_GS_MODE` fields: MODE, CUT_MODE (limit `1024 >> n`), ES/GS_WRITE_OPTIMIZE, ONCHIP | register reference, radeonsi `si_vgt_gs_mode` |
| ES SGPRs: user data, `es2gs_offset`, scratch; ES VGPRs: the VS layout | radeonsi `si_shader.c` `declare_vs_input_vgprs`, `si_shader_es` |
| GS SGPRs: user data, `gs2vs_offset`, `gs_wave_id`, scratch; 8 VGPRs (vtx0, vtx1, prim id, vtx2..vtx5, invocation id) | radeonsi `si_shader.c` (GFX6-8 GS arguments), radv `radv_shader_args.c` |
| ES->GS ring layout: swizzled, element 4 bytes, index stride 64, ADD_TID; `SOFFSET = es2gs_offset`, offset `(4p+c)*4` | radeonsi `build_esgs_ring_desc`, `ac_nir_lower_esgs_io_to_mem.c` |
| GS input read at `gs_vtx_offset*4 + (4p+c)*256` | `lower_gs_per_vertex_input_load` (`base_stride` 64 on GFX6-8) |
| GS->VS ring layout: stride `4*GSVS_RING_ITEMSIZE`, element 4, index stride 16, ADD_TID, 64 records; offset `(j*max_vert_out+k)*4` | radeonsi `build_gsvs_ring_desc`, `ac_nir_lower_legacy_gs.c` |
| Copy shader reads dword `j` at `vertex_id*4 + j*max_vert_out*64` | `ac_nir_create_gs_copy_shader.c` |
| `s_sendmsg`: id 2 GS (op 1 cut, 2 emit, 3 emit-cut, stream SIMM[9:8]), id 3 GS_DONE; `M0[7:0]` wave id; EXEC is sent | Sea Islands ISA, S_SENDMSG |
| Odd strip triangle `i` reaches the GS as `(v_i, v_{i+2}, v_{i+1})` | Khronos Vulkan "Triangle Strips" (unemups4 also records an LN console witness for this order; not used as a source) |
| `VGT_ESGS_RING_SIZE`/`VGT_GSVS_RING_SIZE` are uconfig, 256-byte units; may be unwritten on PS4 | register reference; mesa-ps4 notes |

From these, the VGT vertex id of GS lane `t`, emitted vertex `k`, at `gs2vs_offset` is
`gs2vs/4 + (t/16)*GSVS_ITEMSIZE*16 + k*16 + t%16` (`gs::ring_vertex`), and the GS vertex
offset of an ES vertex in lane `l` of an ES wave at `es2gs_offset` is `es2gs/4 + l`.

## Design

* The ES and GS run as compute-like waves on the existing interpreter through the
  compute admission gate (`compute::accesses` with `Allow { messages, calls }`) and
  `compute_inputs::validate`. Fetch subroutines are allowed only when called through a
  user-data pointer with straight-line control flow; their access summary is merged at
  the call site (`Access::sequence`, `Access::then`).
* The guest's own ring descriptors are used; the module only chooses the offsets the SPI
  would preload. Stores go through a compute `Transaction` (journal with forwarding
  reads), and each GS wave also returns a log of its stores.
* Serialized VGT: one GS wave at a time at `gs2vs_offset` 0; its ES vertices, deduplicated
  per (index, instance), in at most `MAX_ES_WAVES` ES waves from `es2gs_offset` 0. With
  unknown ring sizes one ES wave and one GS wave are used: the least any working ring
  holds.
* Partial ES and GS waves start with only launched lanes in EXEC. Unlaunched lanes have
  lane 0's inputs in case a shader explicitly enables them; their messages are ignored
  and `v_mbcnt` is refused while the inputs are duplicated.
* Output strips become lists, keeping winding and the provoking vertex
  (`PA_SU_SC_MODE_CNTL.PROVOKING_VTX_LAST`) at corner 0 for the copy draw's interpolation
  ABI; cuts end the strip.
* No per-title policy. Budgets: steps, emitted vertices, primitives, store-log bytes and
  1 MiB of ring per draw. The primitive count (including instances) is checked before
  reading or allocating indices and primitive lists. Empty and incomplete draws return
  `skipped_empty_draw` before allocation.

## Refusals (all named)

Registers: `skipped_gs_stage_combination`, `skipped_gs_mode`, `skipped_gs_max_vert_out`,
`skipped_gs_instancing` (GS instancing), `skipped_gs_out_prim`, `skipped_gs_stream`,
`skipped_gs_itemsize`, `skipped_gs_esgs_ring_overflow`, `skipped_gs_gsvs_ring_overflow`,
`skipped_gs_ring_budget`, `skipped_gs_step_rate`, `skipped_gs_missing_*`.
Copy draw: `skipped_gs_copy_output_prim` (point or line output; the draw path assembles
triangle lists only), then every ordinary draw-path refusal of the copy draw's VS/PS
state, for example `skipped_PA_CL_VS_OUT_CNTL_exports` for a misc vector, layer, viewport
index or clip distances.
Draw: `skipped_gs_input_prim` (input other than points, lines, triangles, triangle strip),
`skipped_gs_draw_class`, `skipped_gs_index_type_or_restart`, `skipped_gs_index_extent`.
Shaders: `skipped_gs_launch`, `skipped_gs_es_ambiguous_v2`, `skipped_gs_es_primitive_id`,
`skipped_gs_scratch_trap_debug`, `skipped_gs_missing_user_data`, `skipped_gs_shader_cfg`,
`skipped_gs_admission`, `skipped_gs_lane_identity`, `skipped_gs_fetch_target_not_user_pointer`,
`skipped_gs_fetch_control_flow`, `skipped_gs_export`. Execution: `skipped_gs_message`,
`skipped_gs_message_wave_id`, `skipped_gs_message_after_done`, `skipped_gs_done_missing`,
`skipped_gs_max_vert_out_exceeded`, `skipped_gs_step_budget`, `skipped_gs_output_budget`,
`skipped_gs_primitive_budget`, `skipped_gs_interpreter`. Memory faults stay faults.
Tessellation and other stage combinations keep `skipped_graphics_stage`.

## Batch 15: the copy-shader draw

`DrawEngine::execute_inner` sends every draw with `VGT_SHADER_STAGES_EN != 0` to
`run_staged` (`draw_gs.rs`):

1. Register refusals (`gs::config`), the output topology, and the copy draw's own
   fixed-function state (`validate_state` on the derived VS/PS state) are checked first.
2. Earlier draws are flushed (`flush_for("gs_draw")`): the ES reads memory they may write,
   and resident attachments are materialized.
3. All GS waves run on the CPU, each in a fresh compute `Transaction` that is dropped, so
   a CPU-side refusal leaves guest memory and targets untouched. Each wave keeps its store
   log (ES and GS stores, in order).
4. With batching off, per wave in order: the store log is committed (checked, with undo),
   the copy draw runs, and `flush_for("gs_wave")` completes it before the next wave
   overwrites ring offset 0. The copy draw is the GS draw's registers with
   `VGT_SHADER_STAGES_EN = 0` and `VGT_PRIMITIVE_TYPE = 4`, an auto draw of the wave's
   vertex count, one instance, and the wave's copy-shader vertex ids as the vertex list
   (`DrawEngine::gs_geometry`, used instead of the geometry cache).
5. Nothing is left pending: a GS draw is never replayed from `Pending`.

Known limits:

* A draw-path refusal or GPU failure in a wave after the first leaves the earlier waves
  drawn (partial draw). Fixed-function state is checked before any wave, so only
  data-dependent refusals (for example a non-finite position) can do this.
* Each wave runs its own journal; a GS or ES that reads non-ring memory written by an
  earlier wave of the same draw sees the memory before the draw.
* Cost: one flush per GS wave (64 input primitives), which in resident mode also
  materializes the attachments. Placing waves at distinct `gs2vs_offset` values inside
  `VGT_GSVS_RING_SIZE` and drawing several per flush is the obvious follow-up.

The Little Nightmares draw (`SPI_SHADER_POS_FORMAT = 0x44`) exports POS1 from its copy
shader. See "POS1-3 exports" below: with `PA_CL_VS_OUT_CNTL` 0 it is now admitted, with a
nonzero value it stays `skipped_PA_CL_VS_OUT_CNTL_exports` (layer or viewport index needs
layered targets, not small). Its two RGBA16F targets need the MRT work; the copy draw uses
the same draw path, so nothing GS-specific is needed for MRT.

## POS1-3 exports (all draws)

Register semantics (Mesa `src/amd/registers/gfx7.json`; radeonsi
`si_state_shaders.cpp` `si_get_vs_out_cntl` and the `SPI_SHADER_POS_FORMAT` setup; radv
`radv_shader.c` `radv_get_num_pos_exports`):

* `SPI_SHADER_POS_FORMAT` has `POS0..POS3_EXPORT_FORMAT` in bits 0-3, 4-7, 8-11, 12-15,
  each an `SPI_SHADER_FORMAT` (0 NONE, 1 1COMP, 2 2COMP, 3 4COMPRESS, 4 4COMP).
* The PA reads POS1 only as the misc vector, enabled by `PA_CL_VS_OUT_CNTL`
  `VS_OUT_MISC_VEC_ENA` (bit 21) and used by `USE_VTX_POINT_SIZE`, `_EDGE_FLAG`,
  `_RENDER_TARGET_INDX`, `_VIEWPORT_INDX`, `_KILL_FLAG` (bits 16-20). It reads POS2/POS3
  only as clip/cull distance vectors (`VS_OUT_CCDIST0/1_VEC_ENA`, bits 22-23, with
  `CLIP_DIST_ENA_*`/`CULL_DIST_ENA_*` in bits 0-15). Mesa exports POS1-3 exactly when it
  sets those enables.

So with `PA_CL_VS_OUT_CNTL == 0` (the only value `validate_raster` admits), POS1-3 exports
have no consumer. `validate_state` now admits POS0 4COMP with any defined POS1-3 format
(`pos_format_admitted`; undefined enum values were already `skipped_unknown_draw_state`),
and the graphics ABI (`GraphicsAbi::export`) drops VS `exp pos1..3`. A nonzero
`PA_CL_VS_OUT_CNTL` stays `skipped_PA_CL_VS_OUT_CNTL_exports`. Shaders that export only
POS0 take exactly the old code path. A shader that also exports POS1-3 gets dead private
register loads but the same outputs, stores and control flow (unit test).

## Proposed chapter 09 amendment (for the owner)

"Legacy geometry shaders (GFX6-8 ES -> GS -> copy VS) run ES and GS on the CPU wave
interpreter with the guest's ring descriptors; the runtime plays the VGT (vertex grouping,
ring offsets, GS messages, strip-to-list conversion) one GS wave at a time and draws each
wave through the VS copy shader on the normal draw path. The ring layouts follow Mesa's
legacy GS lowering. Draws without a GS pay one `VGT_SHADER_STAGES_EN` test."
