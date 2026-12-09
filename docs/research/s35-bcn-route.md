# S35: host route for border taps of BC5 and 10_11_11 (LN21)

Date: 2026-12-09. Branch `port/s35-bcn-route`, based on `main` 593f454a.

## The refusal

Little Nightmares run `s35-ln21` (board, read-only) refused pixel shaders with
`image_sample: host-decoded image (BCn/2_10_10_10) has no native host route; no software decode`:
108 refused shader compiles per summary window. The inventory (`gpu-requirements.json`) lists five
refused instruction forms, all plain 2D, no DA, no TFE/LWE:

| Form | Stage | DMASK | Static occurrences |
| --- | --- | --- | --- |
| `image_sample` | Ps | 15 | 999 |
| `image_sample` | Ps | 7 | 107 |
| `image_sample_lz` | Ps | 7 | 484 |
| `image_sample_lz` | Ps | 15 | 6 |
| `image_sample_lz` | Vs | 15 | 31 |

The log line has no descriptor, and the inventory does not link a refused instruction to its
T#/S#. The message was the same for every planner reason, which hid the cause.

## Where main decodes these formats

Main does not decode BCn or packed formats on the CPU or in a compute pass, and has no decoded
copy. `native_textures_host.rs` (`plan_host`, `get_packed`) detiles the guest blocks or packed
texels, unchanged, into a native Vulkan image (`opgpu_vulkan::host_texture_format`:
`BC1..BC7_*_BLOCK`, `A2B10G10R10_UNORM_PACK32`, `B10G11R11_UFLOAT_PACK32`, `R8G8B8A8_SRGB`).
The texture unit of the host decodes the texels. `gcn-spirv` `image/host.rs` keeps GCN's LOD
selection, quantized bilinear and mip weights, and DST_SEL in the shader. There is no software
fallback. A site without a planned route refuses (`image/mod.rs`).

The route decision is `host::route_reason`. The planner (`plan_host`) adds device support
(`HostFormat`), budget, mapping and detiling reasons.

## Which reason refused LN

The inventory holds every host-format T# profile and every S# profile LN used:

- T#s: BC1 sRGB (35/9), BC3 UNORM/sRGB (37/0, 37/9), and BC5 UNORM (39/0) with DST_SEL
  `[X,Y,0,1]`, all with mip chains and tile 13. 10_11_11 FLOAT (6/7) DST_SEL `[X,Y,Z,1]`,
  960x540 down to 15x17, tile 14 (a bloom chain). 2_10_10_10 UNORM 1920x1080 (and one 3D 32^3),
  and RGBA8 sRGB.
- S#s: point/bilinear/trilinear with wrap, CLAMP_LAST_TEXEL or CLAMP_BORDER. The border one is
  raw `[182, 16773120, 105906176, 0]` (clamp 6/6/2, transparent black, bilinear, mip point;
  13,977 occurrences). There are also 8x anisotropic samplers (`[1536|1682, …, 116391936, 0]`).

Every (T#, S#, form) combination was evaluated against `native_format_reason`
(`graphics/gcn-spirv/tests/host_routes_ln21.rs` keeps the deciding cases). Only two route
reasons occur:

1. **`HostFormatFeature`**: BC5 or 10_11_11 with the CLAMP_BORDER sampler, for every form. The
   old rule refused every format with fewer than four components on a border sampler. This
   fits the refused forms: DMASK 7 sample/sample_lz is the RGB 10_11_11 bloom chain, and DMASK 15
   is the BC5 maps.
2. **`Anisotropy`**: an anisotropic sampler with `_lz`, `_l` or `_b`, on every host format.

All other combinations, including BC1/BC3 with every sampler and 2_10_10_10 UNORM, already had a
route. Planner-side reasons (budget, partial mapping, detiling) cannot be excluded from the
log. The refusal now names the reason (below), so the next LN run will show them.

## Route admitted: border taps of R/RG/RGB host formats

**GCN model (main, unchanged).** The software unit (`sampling.rs` `texel`, and the CPU
interpreter `opgpu_gcn::interp::texture`) replaces all four pre-swizzle components of a border
tap with the border colour (transparent black, opaque black or white; the custom table stays
refused), then applies DST_SEL, then filters. The host route uses the same model for
four-component host formats.

**Vulkan.** The Vulkan specification, "Border Replacement", table "Border Texel Components After
Replacement", replaces exactly the components of the image format: one component gives
`Colorr = Br`; two give `[Colorr, Colorg] = [Br, Bg]`; three give `[Colorr, Colorg, Colorb] =
[Br, Bg, Bb]`. Missing components then read the format defaults, not the border colour
(<https://docs.vulkan.org/spec/latest/chapters/textures.html>). The host views use the identity
component mapping, and the shader applies DST_SEL itself (`host::sample`).

**Exactness argument.** GCN and Vulkan agree on every component the format stores: both give
the border colour's component. They disagree only on components the format lacks. When every
DST_SEL is a constant (SEL_0/SEL_1) or a stored component, the shader never reads a lacking
component. Border taps then return exactly the GCN model's values. Interior taps, filtering
weights and mip selection are the route already admitted for four-component host formats.
New rule (`host::route_reason`, `reads_only_stored`):

- Admitted: a host format with fewer than four components, CLAMP_BORDER on a used axis, a plain
  sample form (`sample`, `_l`, `_b`, `_lz`, `_o`), and every DST_SEL constant or stored. LN's BC5
  `[X,Y,0,1]` and 10_11_11 `[X,Y,Z,1]` are this case. BC4 `[X,X,X,1]` and BC6H `[X,Y,Z,1]` follow
  the same rule. The routing test covers all four formats; the GPU test covers BC5, BC4 and
  10_11_11.
- Still `HostFormatFeature`: a DST_SEL that selects a lacking component (for example the
  identity `[X,Y,Z,W]` on BC5), and gathers or gradients, whose border handling is a separate
  contract.

Per format:

| Format | Components | Vulkan view | Border route |
| --- | --- | --- | --- |
| BC1/BC2/BC3/BC7 (UNORM, sRGB) | 4 | BC*_BLOCK | already admitted (unchanged) |
| BC4 UNORM/SNORM | 1 | BC4_*_BLOCK | admitted when DST_SEL reads X or constants |
| BC5 UNORM/SNORM | 2 | BC5_*_BLOCK | admitted when DST_SEL reads X/Y or constants |
| BC6H UF16/SF16 | 3 | BC6H_*_BLOCK | admitted when DST_SEL reads X/Y/Z or constants |
| 10_11_11 FLOAT | 3 | B10G11R11_UFLOAT_PACK32 | admitted when DST_SEL reads X/Y/Z or constants |
| 2_10_10_10 UNORM | 4 | A2B10G10R10_UNORM_PACK32 | already admitted (unchanged) |
| RGBA8 sRGB | 4 | R8G8B8A8_SRGB | already admitted (unchanged) |

Border values are 0 or 1, which every one of these formats represents exactly (UNORM, SNORM,
unsigned and half floats). The texel decode is the host texture unit's. That contract is
unchanged from S35 batches 4a-4c, including its tolerance on interpolated BC1-BC3 palette
entries (the BCn GPU tests compare at 2/255).

## Refusals kept, now named

`HOST_ONLY` is replaced by `NativeReason::host_refusal`, for example
`host-decoded image (BCn/packed) has no native host route (native_anisotropy_instruction_or_lod);
no software decode`. Each planner reason has its own static message. The suffix
`no software decode` is kept.

- **Anisotropic sampler with `_lz`, `_l` or `_b`** (`Anisotropy`): unchanged. GCN's anisotropic
  footprint for an explicit or zero LOD is not published. The host anisotropic profile admits
  only implicit LOD without bias (`host::route_reason`; threshold/bias accepted gap op-1y2.22). Non-host formats refuse the same combination
  ("sampler anisotropy requires a supported native route").
- **2_10_10_10 SNORM/UINT/other**: not used by LN (inventory: UNORM only). It is still refused
  at classification. Note for later: GCN SNORM is `max(c / (2^(b-1) - 1), -1)`, the same rule as
  Vulkan's signed normalized conversion. A SNORM route would need
  `A2B10G10R10_SNORM_PACK32`. Metal has no signed 10:10:10:2 pixel format, so MoltenVK is not
  expected to expose it (not checked on a device).
  UINT needs the integer sampling route. Neither is needed now.
- **Decoded RGBA copy (no native exactness)**: not built. Every LN combination with a route
  reason above is either exact on the native format or refused for a reason a decoded copy
  would not remove: the anisotropic LOD semantics.

## Tests

- `graphics/gcn-spirv/tests/host_routes_ln21.rs`: LN21's BC5 and 10_11_11 profiles with the
  border S# have a route for `image_sample` and `image_sample_lz`. A DST_SEL reading a lacking
  component refuses. An anisotropic `_lz` keeps `Anisotropy`.
- `graphics/runtime/src/shader_host_format_tests.rs`:
  - `host_border_taps_admit_fewer_components_when_dst_sel_reads_only_stored_ones` covers BC5,
    BC4, 10_11_11 and BC6H, each border type, and sample/lz/l/b. It checks the planned route, a
    native sample with no software sample, and that the Vulkan sampler carries the border and
    CLAMP_BORDER. Lacking-component selects and gathers refuse, and the compile error names
    `native_host_format_feature` or `native_anisotropy_instruction_or_lod`.
  - `host_border_taps_of_fewer_component_formats_match_the_gcn_border_model` (ignored, GPU) covers
    BC5, BC4 and 10_11_11 on linear and 1D-thin tiling with all three border colours. A point tap
    outside the image must equal the border colour. A bilinear tap at u = 0 must equal GCN's 1/2
    weight between the border and column 0. Run on MoltenVK (Apple M5 Pro) it passes. A
    deliberately wrong border expectation (0.25) failed, which shows the test can detect a
    wrong border.
- Celeste: the r25/r26 capture harness (method of the S35 ln14 handoff) was run with main and
  with this branch. SPIR-V and specialization keys of all 26 distinct programs (52 files) are
  byte-identical.

No faithful LN replay, pixel result or performance measurement is claimed. The next LN run
should report the remaining host refusals by reason.
