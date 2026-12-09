# S35: pixel-shader inputs POS_Z_FLOAT and POS_W_FLOAT (op-1y2.22)

Little Nightmares run ln26 refused 1458 draws with "PS system input (POS_Z_FLOAT)" and 1247 with
"PS system input (POS_W_FLOAT)". Most of them are in the UE4 GBuffer pass. This note gives the GCN
semantics of both launch VGPRs from public sources, how they map onto Vulkan, the subset that is
admitted, and what remains.

## Semantics (public sources only)

**Register reference.** AMD "CIK 3D registers" v2 (Sea Islands, GFX7;
<https://www.x.org/docs/AMD/old/CIK_3D_registers_v2.pdf>), `SPI_PS_INPUT_ENA`/`SPI_PS_INPUT_ADDR`:

- `POS_Z_FLOAT_ENA` (bit 10): "Per-pixel floating point Z position".
- `POS_W_FLOAT_ENA` (bit 11): "Per-pixel floating point W position".
- For contrast, `PERSP_PULL_MODEL_ENA` (bit 3) says "Provide I, J, 1/W". The W group is W, not 1/W.
- `ANCILLARY_ENA` (bit 13): "Render target array index[26:16], Iterated sample number[11:8],
  Primitive type[1:0]".
- `SPI_BARYC_CNTL.POS_FLOAT_LOCATION` (bits 17:16) selects where "per-pixel floating point position"
  is computed: 0 at the pixel centre, 1 at the centroid, 2 at the iterated sample. `POS_FLOAT_ULC`
  (bit 20) forces the upper-left corner. These fields apply to all four POS_*_FLOAT groups.

**Mesa (radeonsi, RADV, ACO/LLVM through common NIR lowering)**, upstream
<https://gitlab.freedesktop.org/mesa/mesa>, read in a September 2026 tree:

- `src/gallium/drivers/radeonsi/gfx/si_shader_args.c` declares `SI_PARAM_POS_Z_FLOAT` as
  `args->ac.frag_pos[2]` and `SI_PARAM_POS_W_FLOAT` as `frag_pos[3]`.
- `src/amd/common/nir/ac_nir_lower_intrinsics_to_args.c` lowers `load_frag_coord_z` to
  `frag_pos[2]` and `load_frag_coord_w_rcp` to `frag_pos[3]`.
- `src/compiler/nir/nir_builder.c`, `nir_load_frag_coord`: with
  `nir_frag_coord_use_w_rcp`, `gl_FragCoord.w = nir_frcp(load_frag_coord_w_rcp)`.
  `src/compiler/nir/nir_shader_compiler_options.h` defines that flag as "Use frag_coord_w_rcp
  instead of frag_coord_w". radeonsi (`si_gfx_screen.c`) and RADV (`radv_shader.c`) both set it.
- The hardware VGPR therefore holds W, the reciprocal of `gl_FragCoord.w`, and drivers take a
  reciprocal to produce `gl_FragCoord.w`.
- `src/gallium/drivers/radeonsi/gfx/si_state_shaders.cpp` asserts and `src/amd/vulkan/radv_shader.c`
  enforces that `POS_W_FLOAT_ENA` requires one of `PERSP_SAMPLE/CENTER/CENTROID/PULL_MODEL`. This suggests (an
  inference, not documented) that W is produced by the perspective interpolation.
- `src/amd/common/ac_shader_util.c` counts one VGPR per enabled `ADDR` group in bit order. This
  confirms the existing packing in `graphics/drawstate/src/launch.rs`:
  PERSP_*, LINEAR_*, LINE_STIPPLE, POS_X, POS_Y, POS_Z, POS_W, FRONT_FACE, ANCILLARY,
  SAMPLE_COVERAGE, POS_FIXED_PT.

**Vulkan** (Vulkan-Docs `chapters/interfaces.adoc`, `chapters/primsrast.adoc`):

- FragCoord holds "(x,y,z,1/w)".
- "The z component of FragCoord is the interpolated depth value of the primitive."
- "The w component is the interpolated 1/w."
- x/y are at the fragment centre unless sample shading is enabled.
- Polygon rasterization: "The clip coordinate w for a sample is determined using perspective
  interpolation. The depth value z for a sample is determined using linear interpolation."
- The depth-bias section says that bias offsets "the depth values of all fragments". It does not
  say whether FragCoord.z includes the bias.

**Answers to the questions**

- **POS_Z.** POS_Z is the viewport-transformed window Z, `zscale * z_ndc + zoffset`,
  interpolated linearly in screen space. The location follows `POS_FLOAT_LOCATION`, so pixel
  centre in the admitted state. This is exactly Vulkan's FragCoord.z with a host viewport whose
  depth scale and offset equal the guest's.
  - No public source says whether POS_Z includes polygon offset (`PA_SU_POLY_OFFSET_*`).
  - Nor does any public source say whether the `PA_SC_VPORT_ZMIN/ZMAX` clamp applies.
  - Vulkan also leaves open whether FragCoord.z includes depth bias. Both cases are refused.
  - `DB_SHADER_CONTROL.Z_EXPORT_ENABLE` concerns the depth output, not this input.
  - Sample shading and MSAA are refused by the existing single-sample checks.
- **POS_W.** POS_W is the perspective-interpolated clip W, which is `1 / FragCoord.w`. It is not
  1/W.

## Mapping and admitted subset

`graphics/runtime/src/shader.rs` (`GraphicsAbi::initial`):

- `POS_Z_FLOAT` is `FragCoord.z`.
- `POS_W_FLOAT` is `1.0 / FragCoord.w` (`OpFDiv`, the reciprocal Mesa takes in the opposite
  direction).
- The remaining unsupported groups keep a refusal that names the group, for example
  "PS system input (ANCILLARY)".

`graphics/runtime/src/draw.rs` (`pixel_depth_inputs`, called from `validate_state`) admits only
the subset in which every documented term matches. Already in force before this change:
pixel centre (`POS_FLOAT_LOCATION` = 0 and `POS_FLOAT_ULC` = 0, `skipped_pixel_position_location`),
single sample, and `PA_CL_VTE_CNTL` = 0x43f (scale and offset on, `VTX_W0_FMT` = 1).

| Condition | Refusal |
|---|---|
| POS_Z with `POLY_OFFSET_FRONT/BACK/PARA_ENABLE` | `skipped_pos_z_polygon_offset` |
| POS_Z in GL clip space (`DX_CLIP_SPACE_DEF` = 0). The host sees `z' = (z + w)/2` and a doubled scale, so the rounding differs | `skipped_pos_z_clip_space` |
| POS_Z where the host depth scale `maxDepth - minDepth = (zoffset + zscale) - zoffset` is not exactly `zscale` | `skipped_pos_z_viewport_scale` |
| POS_Z where `[ZMIN, ZMAX]` does not contain the depth range, so the clamp could act | `skipped_pos_z_viewport_clamp` |
| POS_W without a PERSP_* group enabled (undefined on hardware, per Mesa) | `skipped_pos_w_without_perspective` |
| POS_W with `PA_SU_SC_MODE_CNTL.PERSP_CORR_DIS` | `skipped_pos_w_perspective_disabled` |

Polygon offset is also refused for every draw by `validate_raster`. The POS_Z-specific name keeps
this refusal in place if that general refusal is lifted.

## Residual difference: interpolation precision

The quantity, the location, the viewport transform and the absence of depth bias match exactly.
What Vulkan does not define is the last-bit precision of evaluating the interpolation:

- for Z, the plane-equation evaluation;
- for W, the perspective interpolation of 1/w followed by our reciprocal.

GCN does not document its evaluation precision either. The same holds for the host-interpolated
PERSP/LINEAR barycentrics, which are already admitted. It also holds for the depth the host
writes and tests, which is the same z_f as FragCoord.z.

Measured on MoltenVK (Apple M5 Pro): the ignored test
`pos_z_and_pos_w_match_gcn_definitions_on_a_perspective_triangle` draws a tilted triangle with
w = 1, 4 and 2.5. Over 1523 interior pixels, it compares the raw POS_Z/POS_W VGPRs, written to an
RGBA32F target, with the formulas evaluated in f64:

- maximum absolute Z error: 4.5e-8, about 1.5 ulp at the triangle's depths;
- maximum relative W error: 2.6e-7, about 2 ulp.

A wrong mapping (1/W instead of W, clip z instead of window z, or a sample offset) would be off by
orders of magnitude.

This residual is the same class as the rasterisation deviation accepted on 2026-10-26
(`docs/research/t5-draws.md`, risk-map row in chapter 15: "subpixel precision of
viewport/rasterisation is implementation-defined"). The owner chose to record it as a separate named gap: ADR-019 and chapter 09 amendments on main
(2026-12-09, "pixel-shader position Z and W"). The proposed text was:

> **Accepted numeric gap (proposed, op-1y2.22): PS position Z/W.** `POS_Z_FLOAT` and
> `POS_W_FLOAT` are read from the host's `FragCoord.z` and `1 / FragCoord.w`. Quantity, location
> (pixel centre), viewport depth transform and the absence of depth bias are exact; draws where any
> of them could differ are refused by name. The last-bit precision of the interpolation (and of the
> reciprocal for W) is implementation-defined in Vulkan and undocumented for GCN, as for the
> host-interpolated barycentrics. Measured on MoltenVK: at most 4.5e-8 absolute in Z and 2.6e-7
> relative in W on a perspective triangle. This is an accepted gap, not a faithful result.

If W must avoid the shader reciprocal, an alternative is a perspective-interpolated varying that
carries the clip W. The host interpolator then computes `1 / Σ(b_i / w_i)` itself. This costs one
interface component and is not implemented.

## ANCILLARY

The GFX7 register reference documents the field positions: render-target index [26:16], iterated
sample [11:8] and primitive type [1:0]. It documents neither the primitive-type encoding nor the
contents of the other bits. Mesa reads only the sample id (4 bits from bit 8) and, in RADV
(`radv_nir_lower_abi.c`), the layer (13 bits from bit 16 before GFX12, wider than the documented
[26:16]). ANCILLARY therefore stays refused ("PS system input (ANCILLARY)", 92 draws in ln26).

Possible exact subset for a follow-up: shaders whose only uses of the word are bit-field extracts
of [11:8] (always 0 in the admitted single-sample state) or [26:16] (0 in non-layered draws, the
host `Layer` in layered draws). This needs a use analysis of the VGPR.

## Celeste

The ln14-handoff method was applied to the r25 (8 frames) and r26 (12 frames) captures: 26 distinct
programs, compiled with and without the native planner's routes. All 150 outputs are byte-identical
between main c862b179 and this branch: SPIR-V, key records, planner records and admission records.
No Celeste draw enables POS_Z or POS_W (`SPI_PS_INPUT_ENA` is 0x2, 0x302 or 0x1302).
