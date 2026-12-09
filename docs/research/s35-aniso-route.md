# S35: native route for anisotropic samples of plain mip chains (LN25)

Date: 2026-12-09. Branch `port/s35-aniso-route`, based on `main` 893cacc8. Bead op-1y2.22.

## The refusal

Little Nightmares run `s35-ln25` (board, read-only, main 893cacc8; black screen, window title
`scanout (draws skipped)`). The last summary window of `opgpu-backend.log` counts these shader
compile refusals (cumulative refused draws):

| Refused draws | Distinct shaders | Refusal |
| --- | --- | --- |
| 2366 | 8 | `sampler anisotropy requires a supported native route` |
| 1402 | 7 | W3: SCC of a per-lane mask |
| 431 | 3 | `PS system input` |
| 102 | 2 | array, cube, volume or BASE_LEVEL view without a native route |

`skipped_shader_compile` is 4301 of the run's refused draws, so the anisotropy refusal is 55% of
them. All eight shaders are ctx 3 pixel shaders, and the refusal is at an `image_sample` (DMASK 15,
plain 2D, no DA). The draw refusal lines show the pass: six colour targets (UE4's GBuffer pass,
the same pass as the sRGB target amendment of 2026-12-09).

## Which textures and samplers

The log line has no descriptor. The discovery catalogue (`discovery skip` lines, which carry T#,
S# and registers per draw) filled up before these shaders ran, so no line pairs an anisotropic
site with its T#. The IB capture holds command buffers only, without descriptor or shader memory,
so offline replay cannot pair them either. The evidence is the requirement inventory
(`gpu-requirements.json`, every T# and S# profile the run decoded) plus the code path that
produces the message:

- `image/mod.rs` emits the message only when the runtime planned no native image, the T# is
  not host-decoded (BCn, packed and RGBA8 sRGB have their own message) and not shaped (arrays,
  cubes, volumes, BASE_LEVEL), and `Sampler::anisotropy` is nonzero.
- The inventory's anisotropic S#s are 8x with XY filters `[3,3]` (anisotropic bilinear), mip
  point, MAX_LOD 4095/256: raw `[1536, 16773120, 116391936, 0]` (wrap, 21,095 occurrences) and
  `[1682, …]` (CLAMP_LAST_TEXEL, 278). Two other S#s carry a ratio but isotropic XY filters, so
  `Sampler::anisotropy` returns 0 for them.
- The only plain (not host-decoded, not shaped) pixel-shader T#s with a mip chain are:

| DATA/NUM format | Size, levels | Tile | DST_SEL | Occurrences |
| --- | --- | --- | --- | --- |
| 8_8_8_8 UNORM | 64x32, 7 | 13 | Z,Y,X,W | 1135 |
| 8_8_8_8 UNORM | 128x64, 8 | 13 | Z,Y,X,W | 22 |
| 8_8_8_8 UNORM | 1024x512, 11 | 13 | Z,Y,X,W | 1936 |
| 16 FLOAT | 64x64, 6 | 14 | X,0,0,1 | 216 |
| 16 FLOAT | 1024x1024, 10 | 14 | X,0,0,1 | 1500 |

`native_format_reason` refused every anisotropic sample of a mip chain with `Multilevel`
(`native_multilevel_lod`): `last_level != 0 && !(aniso == 0 && …)`. A plain T# with an
anisotropic sampler and mips therefore had no native route, went to software sampling, and the
software unit refuses anisotropy. That is the deciding reason for these T#s with the profiles
above (`graphics/gcn-spirv/tests/routes_ln25.rs` checks each one). Single-level plain T#s with the
same samplers already had the hardware anisotropic route; for them only planner-side failures
(budget, device, mapping) could give this message, and the log cannot exclude those. The
material shaders most likely sample the BGRA8 chains (64x32 and 1024x512, tile 13, like the
BCn material textures); the 16 FLOAT chains (tile 14) look like render-target chains and are
admitted by the same rule.

## Why the route was missing

The host-format route (BCn, s35-bcn-route.md) already samples anisotropic mip chains in
hardware: `host::route_reason` admits implicit LOD without bias, with no lower LOD clamp and an
upper clamp at or above the last level, and `host_sampler_levels` gives the Vulkan sampler
`maxLod = LAST_LEVEL` and its mip mode. The plain-format route kept the older single-level
profile: its image is mip zero only, converted exactly into RGBA32F. Nothing in the anisotropic
contract depends on the texel encoding, so only the plain route lacked the chain.

## Change

- `graphics/gcn-spirv/src/image/native.rs` (`native_format_reason`): an anisotropic sample of a
  mip chain is admitted under the host route's rule (no bias, no explicit or zero LOD, no offset,
  MIN_LOD 0, sampler min LOD 0, and with MIP_FILTER on, a sampler MAX_LOD at or above
  LAST_LEVEL). Otherwise it stays `Anisotropy`. Isotropic sampling of a chain keeps `Multilevel`,
  unchanged.
- `graphics/runtime/src/native_textures.rs` and `native_textures_host.rs`
  (`plan_anisotropic_chain`): when the sampler is anisotropic and `host_sampler_levels` selects a
  level past zero, the planner binds the whole chain. Every level is detiled and every element is
  converted exactly into RGBA32F with the conversion of the single-level expanded route
  (`texture::component`, conversion tables, missing components 0 and alpha 1). Visible float
  NaN, infinity or denormal values in any level refuse with `FloatSpecial`. The Vulkan sampler gets
  the guest ratio, the XY filters and the level range and mip mode of `host_sampler_levels`, as for
  BCn chains. The snapshot reuses `get_packed` (whole-chain spans and generations); the expanded
  chain has its own cache and per-draw snapshot key, so it never aliases the single-level
  expanded image of the same T#. There is no compact fallback: over `MAX_NATIVE_TEXTURE_BYTES`
  the site reports `TextureBudget`. A device without filterable RGBA32F reports
  `DeviceCapability`.
- The translator is unchanged: the anisotropic lowering (`native::anisotropic`, explicit quad
  gradients) already let the sampler choose the level.
- Diagnostics: the refusal now names the planner's reason, for example `sampler anisotropy
  requires a supported native route (native_texture_budget)`, as the host refusal does. The PS
  input refusal names the input group (below).

The texel values are GCN's exact conversion, as before. Filtering under anisotropy is the host's
(the threshold/bias amendment of ADR-019, 2026-12-09). Mip level selection is the host's too:
Vulkan rounds its own LOD where GCN uses a 4.8 fixed-point LOD with `floor(lod + 0.5)`, so bands
at level boundaries may sample the neighbouring level (review 1, which noted that the BCn chain
route already relied on this without saying so). The owner extended the ADR-019 anisotropy gap to
cover level selection for BCn and plain chains (main d466e5f4).

## Tests

- `graphics/gcn-spirv/tests/routes_ln25.rs`: every plain chain profile above with both
  anisotropic S#s has a route; trilinear keeps `Multilevel`; `_lz` and `_b` keep `Anisotropy`.
- `graphics/runtime/src/shader_aniso_chain_tests.rs`:
  - RGBA8 UNORM and 16 FLOAT 64x64 four-level chains, MIP_FILTER none/point/linear, CPU and GPU
    tiling modes: route `NativeFloat`, RGBA32F, the level count, the sampler's ratio, level range
    and mip mode, and every byte of the chain against an independent expansion.
  - Named refusals: trilinear (`Multilevel`), `_b`, `_l`, `_lz`, MAX_LOD below the last level and
    MIN_LOD 1 (`Anisotropy`), a float infinity in the last level (`FloatSpecial`), no filterable
    RGBA32F (`DeviceCapability`), a 2048x2048 twelve-level chain (`TextureBudget`); the compile
    errors name the reason.
  - One site with the anisotropic sampler and a MIP_FILTER-none point sampler on the same T#: two
    distinct images (chain and level zero), both cache-hit on replanning; a change in the last
    level refreshes only the chain.
  - Ignored GPU test, passed on MoltenVK (this Mac): level zero sampled through the chain equals
    the exact conversion for both formats.
- `graphics/runtime/tests/support/draw_coverage.rs`
  `gpu_anisotropic_mip_chain_selects_the_footprint_level` (ignored, GPU): a full draw with an 8x
  mip-point sampler over a four-level RGBA8 chain whose levels past zero are constant colours.
  Footprints of 2, 4, 8 and 32 texels per pixel must show levels 1, 2, 3 and 3. Passed on
  MoltenVK; with a deliberately wrong expected level it fails. On main this draw is refused.
- `shader_shape_tests.rs`: an ANCILLARY read is refused as `PS system input (ANCILLARY)`.
- Existing GPU anisotropy tests (`draw_coverage` ratios, min/mag, inactive ratios; atlas border)
  pass on MoltenVK.

Celeste (method of the S35 ln14 handoff, r25 8 frames and r26 12 frames, 26 distinct programs):
the harness compiled each program twice, without native routes (the usual method) and with the
routes the native planner chooses for the capture's descriptors, and wrote the planner's
per-site reasons, routes and bound images. All 150 outputs (52 SPIR-V modules, 52 key records,
26 planner records, 20 admission records) are byte-identical between main 893cacc8 and this
branch. Celeste has no anisotropic site in these captures (78 sites, all ratio 0).

Validation on the Mac (`cargo test --lib --tests --no-fail-fast` in `graphics/runtime` and
`graphics/gcn-spirv`, lld, no C compiler): runtime library 600 passed, 37 ignored, 1 failed;
`draws` 161 passed, 203 ignored; every other suite passes. gcn-spirv: every suite passes except
one test. The two failures, `vhost::tests::profile_sync_logs_rejections_once` and gcn-spirv
`images::point_sampling_emits_only_the_admitted_conversion_and_no_lerp`, fail the same way on
main 893cacc8.

## Expected effect on LN

The eight GBuffer shaders refused at their first anisotropic `image_sample` translate past it
when their T# is one of the plain chains above. They may still stop at a later refusal in the
same shader; the next run shows that, and any remaining anisotropy refusal now names its
planner reason. The offline count cannot be measured from this run: the IB capture has no
shader or descriptor memory, and the discovery catalogue was full before these draws. Upper
bound: the 2366 refused draws of these eight shaders (55% of shader-compile refusals).

Cost: an expanded chain is 16 bytes per texel, a 1024x512 BGRA8 chain about 10.7 MiB. The CPU
snapshot cache keeps at most 128 MiB, so a pass with many such textures may re-detile and
re-convert them. A compact chain (native RGBA8 storage, hardware conversion) would be four times
smaller, but the compact profile (at most one LSB, ASSUMED) is admitted only for over-budget
single-level images; extending it is an owner decision, not part of this change.

## PS system input

The message did not name the input. In the discovery records, shader 0x8853e4c00 (one of the
three refused) runs with `SPI_PS_INPUT_ENA` = 0x2020: LINEAR_CENTER and ANCILLARY. It is the
layered pass of a GS draw (`gs_mode` 0x180033, two RGBA16F targets), so the ancillary word is
read for the render-target array index or the sample id. The other two shaders (0x884f5d800,
0x884f5e800, GBuffer pass) ran after the catalogue was full; their inputs are unknown. The
refusal now names the group (`PS system input (ANCILLARY)` and so on). Supporting ANCILLARY needs
its GFX7 bit layout from a public source and the host's layer and sample index; that is a
separate task.
