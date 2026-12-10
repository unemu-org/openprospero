# S35: pixel shader depth export into Z_16 (ln30 shadow depth pass)

2026-12-10; bead `op-1y2.22`. Worktree `s35-zexport`, branch `port/s35-zexport`, base main
`94667bb2` (rebased from `85263f0a` for the review 1 fixes). Implements the ADR-019 amendment of 2026-12-09 "pixel-shader depth export into 16-bit
depth" (an accepted numeric gap, owner decision) and the matching chapter 09 amendment. No
architecture or ADR files are changed. No Sony code, shader bytes or disassembly are in the
repository; the tests use hand-written programs. No VM, console or board job.

## The ln30 draws

Little Nightmares ln30 refused 227 draws with `skipped_graphics_io`, in one burst at level load
(`s35-io-loops.md`, family 2). The pass is UE4's shadow depth pass with a pixel depth output:

- The PS interpolates one attribute, computes `clamp(s0 + s1 * z)` (`v_mac_f32 ... clamp`), and
  runs `exp mrtz v2, off, off, off vm`, then a zero colour export `exp mrt0 ... compr done`.
  The program has no branch, no call and no EXEC write.
- `SPI_SHADER_Z_FORMAT` is 1 (32_R) and `DB_SHADER_CONTROL` is 0x11 (`Z_EXPORT_ENABLE`,
  `Z_ORDER` = EARLY_Z_THEN_LATE_Z).
- The depth target is Z_16, with `DB_DEPTH_CONTROL` 0x736 (LEQUAL, write).
- `PA_SC_VPORT_ZMIN/ZMAX` are 0 and 1, and the viewport depth range is [0, 1].
- There is no colour target (`CB_TARGET_MASK` 0, `SPI_SHADER_COL_FORMAT` 4).
- `DB_RENDER_OVERRIDE` is 0 and there is no polygon offset.

Two gates refused it:
- the draw gate, on `z_format != 0`;
- the translator, on `exp mrtz` ("export target").

## The change

### Draw gate

`draw.rs` `validate_depth_export` replaces the `z_format != 0` refusal for every pixel shader. It
admits only the amendment's subset and refuses everything else by name:

| Condition | Refusal |
|---|---|
| `Z_EXPORT_ENABLE` clear while SPI exports Z | `skipped_depth_export_disabled` |
| Z export format other than 32_R | `skipped_depth_export_format` |
| stencil test/op value or sample mask export | `skipped_depth_export_stencil_or_mask` |
| `DEPTH_BEFORE_SHADER`, `CONSERVATIVE_Z_EXPORT` != 0, `Z_ORDER` RE_Z or EARLY_Z_THEN_RE_Z | `skipped_depth_export_order` |
| a DB_RENDER_CONTROL depth or stencil clear | `skipped_depth_export_clear` |
| a Z_32_FLOAT target | `skipped_depth_export_z32_float` |
| no Z_16 target, or no active depth/stencil test | `skipped_depth_export_target` |
| polygon offset | `skipped_depth_export_polygon_offset` |
| `DB_RENDER_OVERRIDE(2)` not inert (`FORCE_SHADER_Z_ORDER`, `DISABLE_VIEWPORT_CLAMP`, ...), or `FORCE_HIZ_ENABLE` = FORCE_ENABLE | `skipped_depth_export_render_override` |
| `ZMIN`/`ZMAX` not ordered within [0, 1], or not inside the host viewport depth range | `skipped_depth_export_viewport_clamp` |

**Late Z.** `Z_ORDER` LATE_Z and EARLY_Z_THEN_LATE_Z are both admitted:
- When the shader exports depth, the DB has no depth to test before the shader. Mesa radeonsi
  (`si_state_shaders.cpp`) programs EARLY_Z_THEN_LATE_Z for depth-writing pixel shaders.
- Only forced early tests (`DEPTH_BEFORE_SHADER`) override the order, and they refuse.
- So both admitted values test late, as the amendment's "late Z" requires. The host module has
  `DepthReplacing` and no `EarlyFragmentTests`.

**Z_32_FLOAT.** Such targets are refused. The amendment says these exports are exact and outside
the gap, but the exact route (denormal depths, host flushing) is not implemented here.

**Forced HiZ.** `FORCE_HIZ_ENABLE` = FORCE_ENABLE (1) is inert for other draws, but it is refused
for depth-export draws: whether forced HiZ culls tiles on the rasterized Z range instead of the
exported depth is not documented. FORCE_DISABLE (2) is admitted.

**The clamp range.** It must lie inside the host viewport's depth range. The host enables no
depth clamp, and Vulkan leaves a fragment depth outside the viewport range undefined.

### Program gate

`draw_programs.rs` `depth_export_proof` runs once per analysed program and is cached in
`Analyzed::depth_export`. It requires:
- exactly one `exp mrtz`, with X enabled, not compressed and not DONE;
- that export in a block that runs once on every entry-to-`s_endpgm` path
  (`shader::exports::once_on_every_path`);
- no EXEC write;
- no call.

So every fragment the guest keeps exports its depth exactly once; a partial depth export is not
possible. The refusals are:
- `skipped_depth_export_sequence` (zero or several exports, an export not on every path);
- `skipped_depth_export_partial`;
- `skipped_depth_export_exec`;
- `skipped_depth_export_call`.

Draws with Z export enabled check the proof after the existing export-sequence checks.

### Translation

`shader.rs` `GraphicsAbi::with_depth_export` carries the `ZMIN`/`ZMAX` bits. `draw::shader_abi`
sets it for draws with Z export enabled. `exp mrtz` then does the following:
- Takes X as the depth.
- Records `NONFINITE_DEPTH_EXPORT`, a new refusal bit, for a NaN or infinite depth on a live lane.
  The draw refuses as `skipped_depth_export_nonfinite`; the gap covers finite depths only.
- Clamps the depth to [ZMIN, ZMAX] with `FClamp`, as the DB does.
- Stores the result to `FragDepth` under the lane's EXEC bit.
- With VM set, updates the valid mask as a completion export does.

The module declares `FragDepth` and `DepthReplacing`; a depth export together with a depth clear
is refused. The host converts the depth to D16: this is the accepted gap of at most one UNORM16
code per pixel.

### Fault mask in every stage

All stages of a draw share one fault word (push address slot 8). Every stage reads it at the top of
each loop iteration and after each inlined subroutine (`wave_faulted`, gcn-spirv `flow.rs`) and
stops with `Fault::Wave` when it holds a fatal bit. So `with_depth_export` is set on every stage of
a depth-export draw (`draw::shader_abi`): the VS, and any other stage of the draw, get the flag
`depth_export_draw`, and their mask treats `NONFINITE_DEPTH_EXPORT` as a refusal, like the PS.
Without it, a VS wave that runs after a PS wave published bit 26 records `Fault::Wave`, and the
draw fails as a GPU fault (`gpu_fault`) instead of refusing as `skipped_depth_export_nonfinite`
(review 1, P2). Only the PS carries the clamp range and lowers `exp mrtz`.

### Compilation key

- `AbiKey::depth_export` (the flag and, for the PS, the clamp range) hashes nothing when off, and
  `specialization_fields` adds `depth_export` only for stages of such draws.
- The in-module fault mask includes the new bit only in the stages of depth-export draws.
- Every other module, key and fingerprint is byte-identical (Celeste below).

## Tests

All tests use hand-written programs, assembled with LLVM `llvm-mc -mcpu=gfx701`.

- `draw_programs.rs` `depth_export_proof_admits_one_unconditional_export`:
  - Admitted: one export with or without VM, including after a selection (common tail).
  - Refused: no export, two exports, an export in one arm, exports in both arms, an export
    without X, a compressed export, an export with DONE, a call (`skipped_depth_export_call`), and
    EXEC writes (`s_mov_b64 exec, -1`, `s_wqm_b64 exec, exec`).
- `draw_host_tests.rs` `depth_export_admits_only_the_amendment_subset`:
  - Admitted: the ln30 state shape (LATE_Z and EARLY_Z_THEN_LATE_Z, a narrower clamp).
  - Every refusal of the table above, by name, including `FORCE_HIZ_ENABLE` = FORCE_ENABLE;
    FORCE_DISABLE is admitted, and FORCE_ENABLE stays inert for other draws.
- `draw_host_tests.rs` `every_stage_of_a_depth_export_draw_masks_the_nonfinite_depth_refusal`:
  compiles an authored VS and PS with a counted loop (so the module reads the fault word) through
  `draw::shader_abi` for the depth-export state. Both modules carry the mask that treats bit 26 as
  a refusal, and neither carries the historical constant; for the same draw without a depth export
  both carry the historical constant. It fails without the fix ("Vs: depth-export mask"): the VS
  had the historical mask. A GPU test cannot show the race on the Mac: on a tiled GPU all vertex
  work of a draw runs before its fragment work.
- `shader.rs` `compilation_key_covers_abi_specialization_and_image_catalogues`: a depth export
  and its range change the key; no export keeps the historical key, fingerprint and fields.
- `tests/draws.rs` `depth_export_outside_the_subset_is_refused_by_name` (CPU): two depth exports,
  a Z_32_FLOAT target and a non-32_R format are refused, with pixels and EOP preserved.
- `tests/draws.rs` `depth_export_into_d16_writes_the_clamped_shader_depth` (Vulkan, ignored;
  passed on MoltenVK). The D16 fixture is stored at 0.25 and the interpolated depth is 0.5.
  - An exported 0.3 is stored within one code of 0.3 * 65535.
  - Under LESS, 0.1 passes and is written (the interpolated 0.5 would fail), and 0.3 fails.
  - 1.5 clamps to 65535 and -0.5 to 0, both exact.
  - With ZMAX 0.75, 0.9 clamps to within one code of 0.75 * 65535.
  - With ZMIN 0.4, 0.1 clamps to within one code of 0.4 * 65535; under LESS the clamped 0.4 fails
    against the stored 0.25 (the unclamped 0.1 would pass), so the target keeps 0x4000.
  - NaN and +infinity refuse with `skipped_depth_export_nonfinite` and keep the target.
  - Uncovered pixels keep 0x4000.
- `cargo test --lib --tests` (Mac, Rust only, after the review 1 fixes): runtime 1,020 passed,
  291 ignored; the only failure is `vhost::tests::profile_sync_logs_rejections_once`, which fails
  the same way on main. The ignored D16 GPU tests (`depth_export_into_d16_...` and the two
  `setup_d16_gpu_...` tests) pass on MoltenVK.

## Evidence outside git (temporary test modules, removed)

- **ln30 draw states.** All 60 logged `skipped_graphics_io` discovery records of ln30 were replayed
  from their register snapshots (`refusals.log`), and every one now passes the state gate. The
  matching pak PS (86 identical material programs):
  - passes `program_refusal` and `depth_export_proof`;
  - compiles through `draw::shader_abi` (with `depth_export` in its fields);
  - passes `spirv-val --target-env vulkan1.2`, with `FragDepth`, `DepthReplacing` and the
    `FClamp` to [0, 1].
  The VS of these draws (`0x8843d9200`) is not in the pak scan, so its translation was not
  checked offline.
- **Corpus gate** (`validate_program` and `validate_masks_detail` over 71,556 pak programs):
  identical to main `85263f0a`. The program gate is unchanged; the new proof applies only to
  draws with Z export enabled.
- **Celeste.** The r25/r26 capture-replay audit is identical to main `85263f0a` (176 artifacts,
  `diff -r`). A first run differed in two VS modules, because the in-module fault mask included
  the new refusal bit. The mask now includes it only in the stages of depth-export draws. After
  the review 1 fixes, on `94667bb2` (no code change since `85263f0a`), the audit is again
  identical (r25: 8 frames, 14 programs; r26: 12 frames, 12 programs; 176 artifacts: SPIR-V,
  native SPIR-V, keys, planner output and the per-draw admission and specialization fields of
  every stage).

## What still refuses

- The 32 `skipped_depth_target_slices` draws of the same burst (a six-slice Z_16 depth view): not
  part of this change.
- Depth export outside the subset: Z_32_FLOAT targets, programs with EXEC writes (alpha-tested
  shadow casters that sample with WQM), calls, re-Z, polygon offset, and clamp ranges outside the
  viewport range. All refuse by name as listed above.

No per-frame cost: the program proof runs once per analysed program, and draws without Z export
evaluate one register test more in the state gate.
