# S35 MRT targets: Little Nightmares' GBuffer and `skipped_target_format_or_blend`

Branch `port/s35-mrt-targets`, rebased onto main `43b46487`. This note covers what refused Little
Nightmares' (LN) colour-target draws in run ln24 on the BC-250 and what this branch changes. The
sRGB part implements the owner's accepted gap of 2026-12-09 (ADR-019 amendment "accepted numeric
gap", chapter 09 "sRGB render targets"). This branch does not edit either document.

## Evidence (ln24, read-only)

Sources: `~/op-private/s35-ln24/opgpu-backend.log` and `gpu-requirements.json` on the board.

- **MEASURED.** Every `reason=skipped_target_format_or_blend` line in the log has the same
  target configuration. There are 4 signature lines (occurrences 1, 1000, 2000 and 3000) and 13
  `refusal state` lines. The state lines differ only in shader addresses, `ps_inputs` and
  `db_shader_control` (0x10 or 0x50). The backend's final refusal batch counts 2,749 draws.
- **MEASURED.** In `gpu-requirements.json`, the `fixed_function` draw requirement with this
  refusal has 3,046 refused occurrences. Each of these draws also adds six `colour_format`
  attachment records (slots 0 to 5, 3,046 each, 18,276 in total). The static inventory gives
  the MRT draw's refusal to every slot, so the six records describe one draw, not six faults.
- **MEASURED.** No other target configuration in this run is refused with this key. Separate
  keys: `skipped_target_slice_view` (1,515 attachment records: format 12, views 516096 and
  253952, which are multi-slice views) and `skipped_gs_layer`. Neither is part of this work.

The configuration is UE4's GBuffer pass:

- `CB_COLOR_CONTROL=0x00cc0010`, `CB_TARGET_MASK=CB_SHADER_MASK=0xffffff`,
  `SPI_SHADER_COL_FORMAT=0x444444`.
- 0x4 is `SPI_SHADER_FP16_ABGR`, not 32_ABGR: gfx7.json `SPI_SHADER_EX_FORMAT` has 4 FP16_ABGR
  and 9 32_ABGR.
- `CB_BLENDn_CONTROL=0` on every slot, so ENABLE (bit 30) is clear and blending is off.
- `ATTRIB=0x1ce` (tile index 14, one sample), single slice (view 0).
- Every slot has `INFO.FAST_CLEAR` (CMASK). None has `COMPRESSION` (FMASK).
- Depth is Z32 + S8 with HTILE (`db_z_info=0xa0000003`, `db_depth_control=0x767`).

| slot | INFO | format / number / swap | host storage | export |
|---|---|---|---|---|
| 0 | 0x42730 | 16_16_16_16 FLOAT, STD, ROUND_MODE=1 | RGBA16F | FP16_ABGR |
| 1 | 0xa024 | 2_10_10_10 UNORM, STD, BLEND_CLAMP | A2B10G10R10_UNORM | FP16_ABGR |
| 2, 4, 5 | 0xa828 | 8_8_8_8 UNORM, ALT, BLEND_CLAMP | B8G8R8A8_UNORM | FP16_ABGR |
| 3 | 0xae28 | 8_8_8_8 **SRGB**, ALT, BLEND_CLAMP | none | FP16_ABGR |

## Which rule refuses it

These are the rules on main `b006df2a`.

- `colour::validate_mrt` is the static MRT gate. It loops over the attached slots. On slot 3,
  `target_storage(10, NUMBER_SRGB, SWAP_ALT)` returns `None`, which ends in
  `skip("skipped_target_format_or_blend")`. This is the only rule that fails: slots 0, 1, 2, 4
  and 5 pass every per-slot check (export format, ROUND_MODE, BLEND_CLAMP, blend decode) and the
  draw-wide checks. The test `ln_gbuffer_state_is_refused_only_for_its_srgb_slot` shows this.
- The draw would then fail at run time. `MrtTarget::new` refused any colour metadata
  (`surface.metadata != Default`) as `skipped_target_metadata_or_extent`, and all six LN slots
  have `FAST_CLEAR` set. The single-target path already expands cleared CMASK tiles before the
  draw (`colour_block::expand_before_draw`). The MRT path did not.

Most of the candidate list was already admitted before this branch: 2_10_10_10 UNORM,
16_16_16_16 FLOAT, 8_8_8_8 SWAP_ALT, six MRTs, FP16 exports into these formats, blend off and
partial write masks. The new GPU test checks all of them bit for bit in one draw.

## Changes

1. **Named sub-reasons.** The coarse key is split everywhere it was produced: the MRT gate, the
   single-target `target_format_refusal` and the two run-time storage lookups. Every sub-reason
   keeps `skipped_target_format_or_blend` as a prefix. `draw_signature` already prints full target
   detail for any `skipped_target_*` reason.
   - `..._comp_swap`: the format and number type are admitted with another swap. This includes
     sRGB `COLOR_8_8_8_8` with a reversed swap (STD_REV, ALT_REV).
   - `skipped_target_format_or_blend_srgb`: `NUMBER_SRGB` on a format other than
     `COLOR_8_8_8_8`. The accepted gap covers only that format.
   - `skipped_target_format_or_blend_srgb_blend`: blending enabled on an admitted sRGB target
     (see 3).
   - `..._number_type`: the format is admitted with another number type.
   - `..._format`: the format has no host storage at all.
   - `..._degamma`, `..._rop3`, `..._cb_mode`, `..._color_control`: `CB_COLOR_CONTROL` is not
     `0x00cc0010`. These are DEGAMMA_ENABLE, a ROP3 other than COPY, a MODE other than CB_NORMAL,
     and reserved bits. With MODE=CB_DISABLE drawstate binds no targets, so `_cb_mode` is
     reachable only through a direct call.
   - `..._slot`: a non-MRT draw whose target is not slot 0. This is unreachable, because
     `is_mrt` sends such a draw to the MRT path. It is named anyway.

   The classification runs only after a refusal, so admitted draws pay nothing extra.

2. **CMASK fast clear on MRT draws.** `expand_before_draw` now handles MRT draws too. It
   expands every attached slot that has `FAST_CLEAR`, the same way the single-target path does.
   - Memory is touched only when `colour::validate_mrt` passes, so a refused MRT draw (LN's sRGB
     GBuffer) leaves pixels and CMASK alone.
   - All plans are resolved before the first write, so a refused plan expands nothing.
   - A CMASK that shares physical bytes with any attached plane is refused as
     `skipped_cmask_plane_alias`.
   - `MrtTarget::new` admits `cmask_fast_clear` and refuses FMASK by name
     (`skipped_target_fmask`).

   The exactness argument is the existing one in `draw_colour_block.rs`. Expanding a cleared tile
   writes the clear words into memory, which leaves every logical pixel value unchanged. The draw
   then sees an ordinary surface. The ASSUMED part (hardware expands only the tiles a draw
   touches) is unchanged.

3. **sRGB colour targets (accepted gap).** `COLOR_8_8_8_8` with `NUMBER_SRGB` and either admitted
   swap is admitted on the single-target path and on the MRT path, as two new host storage
   formats in `opgpu_vulkan::ColourFormat`:
   - `Rgba8Srgb` = `R8G8B8A8_SRGB` for `SWAP_STD` (R, G, B, A in memory);
   - `Bgra8Srgb` = `B8G8R8A8_SRGB` for `SWAP_ALT` (B, G, R, A in memory, LN's slot 3).

   Both store the guest's raw bytes with no component permutation (`swap_rb` stays exclusive to
   the historical `Bgra8`). The full per-target CB rules apply, as for every non-RGBA8 format:
   - exports FP16_ABGR or 32_ABGR (as RGBA8);
   - effective alpha-to-mask is refused;
   - `ROUND_MODE=1` is refused (`skipped_CB_COLOR0_INFO_ROUND_MODE`);
   - the host capability query applies.

   Blending stays refused (`skipped_target_format_or_blend_srgb_blend`), because the gap is stated
   for unblended draws only.

   The shader exports linear values and the host attachment write encodes R, G and B. Alpha is
   linear UNORM on both sides.

## Exactness of the LN slots

Each argument compares the GCN colour block (CB) with the Vulkan attachment write. Blending is off
on every LN slot, so no blend rounding or clamping applies, and the narrow-float blend gap is not
used.

- **Slot 0, RGBA16F with FP16_ABGR.** The shader's `v_cvt_pkrtz_f16_f32` already produces binary16
  bits. The recompiled shader reproduces it, and the host attachment stores that value unchanged.
  Vulkan keeps exactly representable values when it converts to 16-bit float. The CB performs no
  conversion, so `ROUND_MODE` does not apply (`rounding()` returns NONE for FP16 into 16F). This
  is exact, with the same scope as batch 3a. The ignored GPU tests on MoltenVK check finite,
  normal inputs only.
- **Slot 1, A2B10G10R10 UNORM with FP16_ABGR.**
  - Swap: Mesa `ac_get_cb_format` maps R10G10B10A2_UNORM to COLOR_2_10_10_10 with SWAP_STD, so R
    is in the low bits. That is the Vulkan `A2B10G10R10_UNORM_PACK32` layout.
  - Conversion: the CB clamps to [0,1] and rounds to nearest (`ROUND_MODE=0`; Mesa sets
    ROUND_MODE only for non-normalized types).
  - Vulkan, "Conversion from Floating-Point to Normalized Fixed-Point": f is clamped to [0,1].
    Implementations should round to nearest, and must return exact integers. This is the same
    contract every admitted UNORM target already relies on (RGBA8 since T5, batch 3b).
  - `BLEND_CLAMP` matters only with blending on.
- **Slots 2, 4 and 5, BGRA8 UNORM SWAP_ALT with FP16_ABGR.** The argument is the same as for slot
  1, with 8 bits per component. SWAP_ALT puts B, G, R, A in memory, which is the historical
  `B8G8R8A8_UNORM` admission.
- **Partial write masks.** The effective mask is the `CB_TARGET_MASK` nibble AND the
  `CB_SHADER_MASK` nibble (`slot_write_mask`). It maps to Vulkan `colorWriteMask` per component,
  including the 10:10:10:2 fields, and components outside the mask keep their bytes.
- **Slot 3, sRGB `SWAP_ALT` with FP16_ABGR: within the accepted gap, not exact.**
  - Why it cannot be exact: the CB encodes linear to sRGB with its own fixed-function encoder, and
    no public source gives it bit-exactly. Vulkan (Framebuffer chapter, "Blend Operations")
    converts the final R, G and B "into the nonlinear sRGB representation ... as described in the
    'sRGB EOTF -1' section of the Khronos Data Format Specification", with no rounding or
    precision rule.
  - What is exact: the export and the layout. The binary16 value the CB receives is the value
    the recompiled shader gives the host attachment, because `v_cvt_pkrtz_f16_f32` is reproduced
    bit for bit. The bytes keep the guest's layout (B, G, R, A).
  - Alpha: linear UNORM, exact by the UNORM argument above.
  - R, G and B: within one code of GCN (ADR-019 amendment 2026-12-09). On this Mac (MoltenVK)
    every binary16 input in [0,1] lands within one code of the f64 IEC 61966-2-1 reference, the
    same reference used in Tests below.
  - The one-code bound against GCN itself is ASSUMED. It follows the D3D 0.6 ULP tolerance, and
    a console table of the CB's encoder would close it.
  - **Clear words.** On GCN, `CB_COLORn_CLEAR_WORD0/1` hold the element's memory bits, which for
    an sRGB surface are already encoded. radeonsi `si_set_clear_color` packs the colour with
    `util_pack_color` in the surface's own (sRGB) format; radv `radv_format_pack_clear_color`
    does the same.
  - **CMASK expansion** writes those words into the cleared tiles through `Mappings::write`,
    byte for byte, so the host encoder never sees them. The GPU test checks the cleared, uncovered
    texels of the sRGB slot against the raw clear words.
  - **Loads, readback and residency** are buffer/image copies (`cmd_copy_buffer_to_image`,
    `cmd_copy_image_to_buffer`; GPU tiling works on buffers). Vulkan copies move raw texel bytes
    and never convert between sRGB and linear. CPU tiling detiles raw bytes, with no component
    permutation for sRGB.
  - **Format aliases.** A resident's identity includes the resolved surface's `num_format`, so a
    UNORM and an sRGB target on the same memory never share an image. The engine publishes the
    first target and reloads raw bytes for the second. The GPU test
    `srgb_and_unorm_aliases_keep_raw_bytes` checks both orders on all four paths.
  - **Texture reads.** The only native route that samples a colour attachment's image directly
    (`native_texture_plan_compatible`) is limited to the historical `Bgra8` source, and a unit
    test now pins that sRGB sources are excluded. A texture of an sRGB target's memory (UNORM or
    sRGB T#) therefore reads the published raw bytes once, with the T#'s own decode. Nothing is
    decoded twice.

## Tests

Host tests:

- `draw_colour.rs`:
  - `storage_admits_exactly_the_batch_formats_with_std_swap`: sRGB `8_8_8_8` maps to
    `Rgba8Srgb` (STD) and `Bgra8Srgb` (ALT), and to nothing else.
  - `storage_refusals_name_their_cause_under_the_coarse_prefix`: every (format, number, swap)
    that `storage` refuses gets the right sub-reason and the prefix.
  - `color_control_refusals_are_named`.
- `tests/mrt.rs`:
  - `ln_gbuffer_infos_equal_the_ln24_registers`: the fixture's INFO words equal the logged
    0x42730, 0xa024, 0xa828, 0xae28 and 0xa828.
  - `ln_gbuffer_routes_and_named_refusals`, which checks:
    - the exact LN state (sRGB slot 3) is admitted, also with LN's ATTRIB, partial masks, and
      sRGB on any 8_8_8_8 slot in either swap;
    - a blended sRGB slot gives `_srgb_blend`, while a blended UNORM slot beside the sRGB slot is
      admitted;
    - sRGB on 16F or 10:10:10:2 gives `_srgb`, and a reversed swap gives `_comp_swap`;
    - ROUND_MODE=1 on the sRGB slot is refused;
    - `_number_type`, `_format`, `_degamma`, `_rop3` and `_color_control` each have a case.
  - `fp16_export_rounding_moves_the_reference_srgb_code_by_at_most_one`: CPU only, over
    2^22 + 1 linear f32 values in [0,1]. The binary16 round-toward-zero export alone moves the
    f64 reference code by at most one; 107,651 values move. GCN performs the same export, so this
    is not part of the gap. It is why the gap is measured against the binary16 value.
- `tests/colour_formats.rs`:
  - `srgb_single_targets_are_admitted_unblended`: both swaps are admitted, with FP16 and 32_ABGR
    exports. Blending gives `_srgb_blend`, ROUND_MODE gives
    `skipped_CB_COLOR0_INFO_ROUND_MODE`, and the reversed swaps give `_comp_swap`.
  - `colour_target_refusals_are_named` now expects the sub-reasons.
- `tests/draws.rs`: the Celeste-like replay asserts that no `skipped_target_format_or_blend*`
  refusal appears, matched by prefix.
- `vulkan`:
  - `gfx7` table test for the new formats.
  - `tiling`: sRGB plans never permute components.
  - `guest_surface`: an sRGB attachment is never a native texture source.

Ignored GPU tests (MoltenVK). All passed on this Mac; each runs on all four paths (faithful and
resident, GPU and CPU tiling):

- `ln_gbuffer_six_targets_match_the_cb_model`: LN's six-slot GBuffer, slot 3 sRGB and, as a
  control, slot 3 UNORM.
  - Inputs: FP16 exports with authored values that clamp on both sides and avoid rounding ties.
  - Variants: full and partial masks (slot 0 0xb, slot 1 0x5, slot 3 0xa, slot 4 0x7), each with
    and without FAST_CLEAR and fully cleared CMASKs.
  - Checks:
    - Every covered texel equals the CB model bit for bit: binary16 bits; clamp plus
      round-to-nearest UNORM; SWAP_ALT order; masked components kept.
    - The exception is the sRGB slot's R, G and B, which must be within one code of the f64
      reference. Its alpha is exact.
    - Uncovered texels keep the old bytes or the raw clear words, the sRGB slot included.
    - CMASK reads as expanded after a fast-clear draw.
- `srgb_slot_encodes_every_fp16_value_within_one_code`: every binary16 value in [0,1] (bits
  0..=0x3c00, 15,361 values), exported as FP16 into LN's sRGB slot 3 in the six-target
  configuration.
  - Method: a pixel shader assembled with LLVM `llvm-mc -mcpu=gfx701` builds the value from the
    pixel position, across two full-screen RECTLIST draws.
  - Result: every code is within one of the f64 IEC 61966-2-1 reference applied to the binary16
    value. On MoltenVK, 1,643 of 15,361 differ by exactly one and none by more, the same on all
    four paths.
  - Boundary values: the 510 values on both sides of the 255 code boundaries are checked by name.
  - Alpha: exact for every value except the single rounding tie (0.5 × 255 = 127.5), which may
    be 127 or 128.
  - The other five slots hold their exact constants.
- `srgb_and_unorm_aliases_keep_raw_bytes` (single target, both swaps):
  - Setup: an sRGB draw, then an alpha-only UNORM draw on the same bytes; then the reverse order.
  - Check: R, G and B after both draws equal the first draw's own stored bytes, so the reload
    and publish neither decode nor re-encode.
  - Also: an alpha-only sRGB draw keeps the loaded R, G and B bytes (17).
- `blended_srgb_slot_is_refused_without_expanding`: LN's GBuffer with a blended sRGB slot and
  cleared CMASKs is refused as `_srgb_blend`, and no pixel or CMASK byte changes.
- `mrt_cmask_aliasing_another_target_is_refused`.
- `vulkan`'s `gpu_colour_formats_round_trip_authored_texels` now also covers the two sRGB
  formats: an upload and readback through the sRGB images return the bytes unchanged.

Mutation checks, each run with `--no-fail-fast`. Every one makes at least one test fail, and all
pass with the code as committed:

| Mutation | Failing test(s) |
|---|---|
| `validate_mrt` guard removed from the MRT expansion | `blended_srgb_slot_is_refused_without_expanding` |
| Expansion skipped | `ln_gbuffer_six_targets_match_the_cb_model` |
| sRGB blend refusal removed | `blended_srgb_slot_is_refused_without_expanding`, `ln_gbuffer_routes_and_named_refusals`, `srgb_single_targets_are_admitted_unblended` |
| `Bgra8Srgb` storage replaced by `Bgra8` | six tests, including the six-target, sweep and alias tests |

Results:

- Runtime `cargo test --lib --tests`: 936 passed, 277 ignored, 1 failed. The failure is the known
  `vhost::tests::profile_sync_logs_rejections_once`.
- `--test mrt --test colour_formats --include-ignored`: 16 + 20 passed.
- `vulkan` `--lib`: 264 passed, plus the ignored GPU round trip.

## Celeste

- **Method.** I used the ln16b capture harness (`/private/tmp/op-s37/ln16b-captures-main.rs`,
  r25 with 8 frames and r26 with 12 frames). For each frame it also writes every draw's
  `DrawEngine::state_refusal`, `colour::export_rounding`, `is_mrt` and the full
  `draw::shader_abi(..).specialization_fields()`. I ran it on unmodified `b006df2a`, after the
  first commit, and after the sRGB change. Main `43b46487` changes only documentation.
- **Result.** All 72 output files are byte-identical in every run: 26 SPIR-V modules, 26 keys and
  20 admission files. Those files cover 245 draws, all admitted, `rounding=0x0`, `mrt=false`.
- **Cost.** Celeste's path gains no per-draw work.
  - Its RGBA8 target keeps the historical `Bgra8` route.
  - The sRGB variants are new match arms in `storage`.
  - Sub-reasons are computed only after a refusal.
  - `expand_before_draw` keeps its first test (any FAST_CLEAR target).

## Remaining named refusals for LN's colour targets

- None for the GBuffer configuration: its six slots (sRGB included) and FAST_CLEAR are admitted.
  Refusals further along these draws, such as Z32/S8 HTILE state and shader gates, were not
  reached in ln24 and are not known yet. The next board run shows them.
- `skipped_target_format_or_blend_srgb_blend`: blending into sRGB targets (none in ln24).
- `skipped_target_slice_view`: multi-slice colour views. This is a separate bead, not this
  branch.
- **Closing the sRGB gap (plan B).** Measure the CB's encoder on a PS4: render all binary16 values
  in [0,1] through FP16 exports into an sRGB target. If the measured table is a function of the
  binary16 input, encode in the recompiled shader and store through a UNORM view of the same
  bytes (k/255 converts to k exactly).
