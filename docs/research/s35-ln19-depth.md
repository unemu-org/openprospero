# S35 ln19: depth/stencil, HTILE, varying-limit and sampler refusals

2026-12-09. Base `d7b51819` (main), worktree `s35-ln19-depth`, branch `fix/s35-ln19-depth`.
Evidence: the ln19 run on the BC-250 (`opgpu-backend.log`, `gpu-requirements.json`,
`opgpu-ibs/`), read only. No title shader bytes or disassembly are in this note or its tests;
only register values from the refusal lines appear.

Per 3D frame the run refused 29 `skipped_depth_stencil`, 13 `skipped_maxVertexOutputComponents`,
7 `skipped_htile_layout`, about 1 `skipped_depth_target_format` and about 1
`sampler anisotropy custom threshold/bias`.

## Register evidence

The inventory's `skipped` section overflowed (351 records kept of 21 421), so the depth classes
have no kept records. Their values come from the one-per-signature refusal lines in the log. The
captured IBs (submits up to 501) belong to the loading screen and contain no draw with
`DEPTH_BOUNDS_ENABLE`. The varying records are among the kept records.

### skipped_depth_stencil (5 signatures, all on a Z_32_FLOAT/S8 target)

| DB_DEPTH_CONTROL | Z | write | bounds | ZFUNC | stencil | back face |
|---|---|---|---|---|---|---|
| `0x00000778` | off | off | on | ALWAYS | off | off |
| `0x0000076a` | on | off | on | GEQUAL | off | off |
| `0x007007eb` | on | off | on | GEQUAL | on, ALWAYS | on, ALWAYS |
| `0x00000579` | off | off | on | ALWAYS | on, NOTEQUAL | off |
| `0x00000279` | off | off | on | ALWAYS | on, EQUAL | off |

`DB_RENDER_CONTROL` is 0 in all of them; `z_format=3 stencil_format=1`, single slice, read and
write bases equal. The only bit outside main's admitted set is `DEPTH_BOUNDS_ENABLE` (bit 3).
`DB_STENCIL_CONTROL`, `DB_STENCILREFMASK(_BF)` and `DB_DEPTH_BOUNDS_MIN/MAX` were not logged;
main already decodes the stencil state (`StencilState::decode`), and the bounds are checked per
draw (below). These are UE4's deferred-light passes (bounds = the light's depth extent).

### skipped_htile_layout (7 per frame)

`DB_Z_INFO=0xa0000001` (Z_16, TILE_MODE_INDEX 0, TILE_SURFACE_ENABLE, ZRANGE_PRECISION),
`DB_STENCIL_INFO=0x20000000` (no stencil, TILE_STENCIL_DISABLE), `DB_HTILE_SURFACE=0x8`
(PRELOAD only), single slice, sizes 2048², 1024², 512², 256² (shadow maps). Two forms: the depth
pass (`DB_DEPTH_CONTROL=0x736`, Z LEQUAL + write) and the in-place decompress
(`DB_DEPTH_CONTROL=0`, `DB_RENDER_CONTROL=0x60`). Main refused because the Z-only HTILE profile
required `z_format == 3`.

### skipped_depth_target_format (about 1 per frame)

`DB_DEPTH_CONTROL=0x736`, Z_16, `slices=(0, 6)`: a six-slice depth view (cube shadow map,
layered rendering). The format is admitted; the slice view is the gap.

### skipped_maxVertexOutputComponents (13 per frame)

| VS | PS | SPI_VS_OUT_CONFIG (exports) | NUM_INTERP | PS reads params | components needed |
|---|---|---|---|---|---|
| `0x8853d6800` | `0x884fcb800` | `0x16` (12) | 11 | 1..11 | 140 |
| `0x8853d6800` | `0x884fcc000` | `0x16` (12) | 12 | 0..11 | 152 |
| `0x8853d9400` | `0x884fdb800` | `0x20` (17) | 16 | 1..16 | 200 |
| `0x8853d9400` | `0x884fdc000` | `0x20` (17) | 17 | 0..16 | 212 |

All PS_INPUT_CNTL entries are plain offsets (no FLAT_SHADE, no DEFAULT_VAL). The corner interface
needs `(3 * read parameters + 2) * 4` components (`shader::varying_components`).

Device limits (vulkaninfo): RADV GFX1013 (BC-250, Mesa 26.3.1) `maxVertexOutputComponents=128`,
`maxFragmentInputComponents=128`, no `VK_KHR_fragment_shader_barycentric`; MoltenVK on the M5 Pro
124/124, with the barycentric extension. The interface fits at most 10 read parameters on RADV.

### Sampler anisotropy (about 1 per frame)

PS `0x8846c2000`, `S#=[0x00000692, 0x00fff000, 0x06f00000, 0]`: `MAX_ANISO_RATIO=3` (8x),
`ANISO_THRESHOLD=0`, `ANISO_BIAS=0`, anisotropic XY filters. Mesa's descriptor encodes
threshold `ratio/2` and bias `ratio`, the only form a Vulkan `maxAnisotropy` reproduces on GFX7.

## What changed

### Depth bounds: admitted where the device has `depthBounds`

- CIK `DB_DEPTH_CONTROL.DEPTH_BOUNDS_ENABLE` with `DB_DEPTH_BOUNDS_MIN/MAX` (floats) tests the
  depth stored at the pixel, independent of `Z_ENABLE`
  ([CIK 3D registers](https://docs.amd.com/v/u/en-US/CIK_3D_registers_v2), DB_DEPTH_CONTROL).
  Mesa programs exactly these fields for the API tests: radeonsi `si_create_dsa_state` /
  `si_pm4_emit_dsa`
  ([si_state.c](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/si_state.c)),
  RADV `radv_emit_depth_stencil_state`
  ([radv_cmd_buffer.c](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/radv_cmd_buffer.c)),
  from Vulkan's `depthBoundsTestEnable` / `minDepthBounds` / `maxDepthBounds`.
- `draw.rs`: `DEPTH_BOUNDS_ENABLE` joins the admitted bits; `bounds_test` (inert without a Z
  plane, as the register reference states) makes the DB active, so a bounds-only draw (`0x778`)
  binds and loads the depth plane read-only. `depth_bounds` refuses
  `skipped_depth_bounds_range` outside [0, 1] or for NaN (Vulkan requires the range without
  `VK_EXT_depth_range_unrestricted`); an empty range is legal and fails every pixel in both. A
  depth or stencil clear under the bounds test is conditional and refuses
  `skipped_depth_clear_conditional_test`. A device without `depthBounds` refuses
  `skipped_depth_bounds_device`.
- `opgpu-vulkan`: the device enables `depthBounds` when reported (`supports_depth_bounds`).
  `DepthBuffer.bounds` reaches `GraphicsRecipe.depth_bounds`; a pipeline with the test gets
  `DynamicState::DEPTH_BOUNDS` appended and `vkCmdSetDepthBounds` per draw (`Prepared.depth_bounds`).
  The range never enters the pipeline key, so per-light bounds do not create pipelines. Pipelines
  without the test keep their exact create info and key.
- MoltenVK reports `depthBounds = true` on the M5 Pro. The ignored GPU test
  `setup_depth_bounds_gpu_test_the_stored_depth` separates stored-depth from fragment-depth
  semantics (stored 0.25, fragment 0.5; ranges [0, 0.3] pass and [0.4, 1] fail, the opposite of a
  fragment test). It passed on MoltenVK. RADV maps the API directly to the register (above).

### Z_16 Z-only HTILE: admitted

- The Z-only HTILE word and its 8x8 granularity do not depend on the Z format: RADV initializes
  any Z-only HTILE to `HTILE_Z_UNCOMPRESSED`
  ([radv_image.h](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/vulkan/radv_image.h),
  [ac_descriptors.h](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/amd/common/ac_descriptors.h)),
  AddrLib1 `ComputeHtileInfo` sizes it from pitch, height and pipes, and radeonsi fast-clears any
  Z format through ZMASK=0 and `DB_DEPTH_CLEAR` (`si_fast_clear`, `si_can_fast_clear_depth`;
  [si_clear.c](https://github.com/chaotic-cx/mesa-mirror/blob/main/src/gallium/drivers/radeonsi/si_clear.c)).
- `draw_htile.rs`: `resolve_target` admits Z_16 and Z_32_FLOAT. `clear_bits` now returns the
  32-bit plane fill word: the register bits for Z_32_FLOAT; for Z_16 the UNORM16 value in both
  halves. The DB's float-to-UNORM16 rounding of `DB_DEPTH_CLEAR` is not documented, so only values
  whose product with 65535 is an integer (0 and 1 among them) admit; others refuse
  `skipped_htile_clear_value_z16_rounding`. Clear-state reuse compares fill words.
- `draw_depth_block.rs`: the in-place decompress accepts 2-byte planes with the same fill word.
- `vulkan/tiling.rs`: the compute HTILE transfer profile accepts 2-byte depth elements; the GPU
  LOAD's `cmd_fill_buffer` writes the same word.

### Slice-view depth targets: refused by a new name

`skipped_depth_target_slices` now names a `DB_DEPTH_VIEW` range other than slice 0 (cube or array
depth, layered rendering) apart from `skipped_depth_target_format`. It belongs with the
slice-view colour targets of the ln19 diagnosis, not with formats.

### Varying limit: refused by name, now with the measurement

No drop or packing is applied. `parameter_mask` already counts only the parameters the PS reads
through `SPI_PS_INPUT_CNTL` (the 12- and 17-export VS lose one parameter each with the
NUM_INTERP 11 and 16 shaders), so the remaining exact reductions are:

- inputs listed in NUM_INTERP that no `v_interp_*` reads (attribute drop), and
- channels no `v_interp_*` reads (per-channel packing, `3 * ceil(channels / 4) + 2` Locations).

Neither can be shown to fit: the PS programs are not in any captured dump (the ln17 and ln19
`draw-frame.opgpdump` files do not map these addresses), and 17 fully read parameters need 212
components against 128 or 124. Packing would also change the corner interface's SPIR-V. The
refusal stays `skipped_maxVertexOutputComponents`, and the first refusal per shader pair now logs
`varying limit refusal ... vertex_components=need/limit interpolated_attrs=
interpolated_channels= packed_vertex_components= interp(attr->chan_mask)=` from the PS program,
so the next run measures whether packing would fit. If it does not, the fix is outside packing:
corner data read from the vertex-prepass buffer instead of varyings (a design change).

### Sampler anisotropy threshold/bias 0: refusal kept

Vulkan has only `maxAnisotropy`; RADV encodes it with Mesa's threshold and bias, so a GFX7 sampler
with threshold 0 and bias 0 and ratio 3 has no Vulkan equivalent. Admitting it would be an
approximation of an implementation-defined filter, an owner decision (accepted gap) rather than a
code fix. One draw per frame.

## Tests

- `draw_host_tests.rs`: `depth_bounds_admission_range_clear_and_slice_views` (the five ln19
  `DB_DEPTH_CONTROL` values on D16 and D32/S8, range and NaN refusals, inert without a Z plane,
  conditional clear, reserved bits, slice and format names); `z16_htile_layout_and_clear_word`
  (the ln19 shadow-map registers, layout equal to Z_32, fill words, rounding refusal).
- `draw_depth_block.rs`: `z16_uniform_clear_is_materialised_as_unorm16_or_refused_by_name`.
- `draw_htile.rs`: `cleared_z16_htile_plans_gpu_load_and_cpu_control_with_unorm16_word`.
- `vulkan`: `depth_bounds_are_dynamic_and_leave_other_pipelines_unchanged`,
  `d16_fast_clear_fills_the_unorm16_word_and_keeps_the_raw_snapshot`.
- `tests/draws.rs`: `setup_depth_bounds_state_and_modules_validate` and the ignored GPU test
  `setup_depth_bounds_gpu_test_the_stored_depth` (passed on MoltenVK).

## Validation (Mac, MoltenVK on the M5 Pro)

- `cargo test --no-fail-fast` in `graphics/runtime`: every integration suite passes (draws 142,
  192 ignored); the library has one failure, the known
  `vhost::tests::profile_sync_logs_rejections_once`. `graphics/vulkan`: 241 passed.
- `cargo test --no-fail-fast -- --include-ignored` in `graphics/runtime`: the new GPU test passes.
  The other failures are private-capture tests without their data, the known lib failure, two
  lib GPU tests and six draws GPU tests that fail identically on `d7b51819` when run alone, and
  three resident accounting tests that fail only inside the full parallel run and pass alone on
  both trees.
- Celeste r25/r26 captures (method of the ln14 handoff): 26 distinct programs, SPIR-V and
  specialization keys byte-identical between `d7b51819` and this branch. No compiler or ABI code
  changed; pipelines without the bounds test keep their create info and key.

## Review 1 fix

2026-12-09, against `56d1c74c`; review part B in the external
`s35-slice-depth-review1.txt`. `GraphicsRecipe::with_info` now uses a nine-entry
stack array and passes only its active prefix to Vulkan: five ordinary states,
optionally three dynamic blend states, then optionally `DEPTH_BOUNDS`. This
preserves the original state order and pipeline identity while removing the
`Vec` allocation and dynamic-blend reallocations from each create-info build.
The bounds-disabled draw path is allocation-free again.

`depth_bounds_are_dynamic_and_leave_other_pipelines_unchanged` now checks all
blend/bounds combinations, with and without a depth attachment. It reuses the
existing thread-local allocation counter to measure two successive `with_info`
calls with allocation-free callbacks. The original implementation fails with
**2 allocations** on the ordinary bounds-disabled path; the fixed implementation
reports **0** for every tested combination. Only test visibility was widened to
reuse the counter; no production allocation instrumentation was added.

Celeste r25/r26 was freshly audited with the external
`/private/tmp/op-s37/ln16b-captures-main.rs` harness, using the ln14 handoff method.
The baseline is an external source snapshot of `56d1c74c`, and the comparison
includes both fixes in this follow-up. r25: 8 frames, 14 distinct programs;
r26: 12 frames, 12 distinct programs. **26/26 SPIR-V modules and 26/26
specialization key maps are byte-identical**. The temporary runtime test hook
was removed; no capture bytes or disassembly entered the repository. Logs,
comparison results and generated modules remain under
`/private/tmp/op-s37/ln19-review1/` (`capture-before.log`, `capture-after.log`,
`capture-compare.log`, `allocation-before.log`).

## Anisotropy gap

2026-12-09 owner decision: ADR-019's "accepted sampling gap" amendment and
chapter 09 amendment, committed on main as `0bead740` (`op-1y2.22`). This supersedes
the threshold/bias refusal retained earlier in this note. `Sampler::anisotropy`
no longer refuses `ANISO_THRESHOLD`/`ANISO_BIAS` values that differ from Mesa's
derivation. Native sampling keeps `maxAnisotropy = 1 << MAX_ANISO_RATIO` (2/4/8/16
for active guest anisotropy). The LN19 descriptor now admits at **8x**. The host
chooses taps, so filtered values may differ from GCN within the accepted gap.

Device feature and ratio-limit checks are unchanged: unsupported ratios retain
`skipped_sampler_anisotropy_device` and the Vulkan descriptor path's
`native sampler anisotropy device capability mismatch`; the ratio is never
clamped. Reserved ratios, mixed anisotropic/isotropic XY filters, custom
`PERF_MIP`, and anisotropy with unnormalized coordinates keep their existing
named refusals. The software sampler still refuses active anisotropy.

Tests cover all 8 threshold values and 64 bias values across every active
ratio and both anisotropic filter families; the exact LN19 register descriptor;
remaining named refusals; native sampler planning and validated explicit-gradient
SPIR-V for standard, zero and maximal threshold/bias; and disabled device
anisotropy or limits from 1x through 16x (including a 7.5x limit).

Validation for both fixes used `RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`RUSTC_WRAPPER=`, `CC=/usr/bin/false`, `CXX=/usr/bin/false`, and the dedicated
`CARGO_TARGET_DIR=/private/tmp/op-s37/ln19-review1-target`. Every test invocation
used `rtk cargo test --offline`:

- `graphics/gcn --no-fail-fast`: **77 passed**, 3 ignored.
- `graphics/vulkan --no-fail-fast`: **241 passed**, 16 ignored.
- `graphics/gcn-spirv --lib --test errors`: **23 passed**.
- `graphics/runtime --no-fail-fast`: **531 library passes**, 8 failures,
  30 ignored; every integration suite passes, including **142 draws tests**
  (192 ignored). A fresh baseline library run has the same eight failures:
  seven colour-block tests cannot create a Vulkan instance
  (`ERROR_INCOMPATIBLE_DRIVER`), and the existing
  `vhost::tests::profile_sync_logs_rejections_once` failure. Failure names were
  compared mechanically (`runtime-baseline-compare.log`). GPU rendering was
  not exercised by this follow-up.
- Changed Rust formatting and `git diff --check` pass; existing unrelated
  formatting in `batch.rs` and `texture.rs` was preserved.

The dedicated target directory, temporary baseline source snapshot, and newly
generated `graphics/{gcn,gcn-spirv}/Cargo.lock` were removed after validation.
No C was compiled or linked, no VM was used, and no commit, merge or push was
made. Beads lookup/create attempts failed on the shared store with
`openat LOCK: operation not permitted`; no bead was updated or closed.
