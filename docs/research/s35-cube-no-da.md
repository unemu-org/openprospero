# S35: cube T# sampled with DA clear

2026-12-09. Base `main` 0bead740, branch `port/s35-cube-no-da`.
No title code, shader bytes or disassembly is included in this note or its tests.

## Question

In the ln19/ln20 Little Nightmares runs, five pixel shaders (PS 0x884ff4000, 0x8843f6a00 and
0x8853e1800, the cube mip-filter passes, plus 0x8843fa400 and 0x8843f9000) were refused at compile
time with `image_sample_l: MIMG cube T# without DA (face_id unmeasured)`. The refused
instructions are `image_sample_l` with DMASK 0xf or 0x7, R128 clear (256-bit T#), DA clear. The
T# at the refused draws is TYPE 11 (cube), 128x128, 16_16_16_16 FLOAT, BASE_ARRAY 0, LAST_ARRAY 5
(one cube), levels 0..7; the sampler clamps to edge, aniso 0.

On GCN the shader projects the direction itself (`v_cubeid/sc/tc/ma`) and the MIMG instruction
carries `x, y, face_id`. The MIMG word has no dimension field on GFX6-9: the T# TYPE and DA select
the address layout. The translator refused because no source said whether a cube T# with DA clear
still reads `face_id` from the third address register.

## Guest evidence

The shader bytes are not in the evidence. `opgpu-ibs` on the board (ln19, ln20) holds only IBs and
the compositor frame; the inventory and the backend log keep only per-opcode census rows and the
refused instruction, not the program. No register layout of the guest code could be read, so the
guest program is not used as evidence here. The inventory does show the census pairing:
`v_cubeid_f32`, `v_cubesc_f32`, `v_cubetc_f32` and `v_cubema_f32` each appear 849 times in ln19, and
every refused or recorded MIMG record in the ln19 log has DA clear (1413 records, none with DA set).
So the PS4 shader compiler emits cube samples with DA clear as its normal form.

## Public sources

- AMD *Sea Islands Series ISA* (2013), `oracles/amd/ci-isa.pdf`
  (SHA-256 `a62ed1c0c1fb3f3215ed6cf45218c70d4caf059398906f645d6a366a70abde98`):
  - 8.2.2 table 8.8 and 8.2.3 table 8.9: the cube row is `x, y, face_id` (then `mipid`, `lod` or
    `clamp`), "For cubemaps, face_id = slice * 8 + face". The tables have no DA column; the cube
    row is listed once, like the 3D row (`x, y, z`).
  - 8.2.4 MIMG fields: "DA: Shader declared an array resource to be used with this fetch. When 1,
    the shader provides an array-index with the instruction. When 0, no array index is provided."
  - 8.2.5: "When DA is zero, the hardware does not send an array index to the texture cache. If
    the texture map was indexed, the hardware supplies an index value of zero. Indices sent for
    non-indexed texture maps are ignored."
  - The text does not say whether the face of a cube counts as an array index. The Southern
    Islands manual (`oracles/amd/si-isa.pdf`, SHA-256 `f09c4c53...`) has the same tables and text.
    By itself the ISA does not settle the question.
- Mesa radeonsi, read in `~/src/orbis-ports/mesa-ps4` history (public Mesa commits):
  - `2176b3b09f4` (2014-07-03, "radeonsi: only use new versions of LLVM image and sample
    intrinsics") introduced `tgsi_is_array_sampler()`: 1D/2D arrays, cube arrays, 2D MSAA arrays.
    `TGSI_TEXTURE_CUBE` and `TGSI_TEXTURE_SHADOWCUBE` are not in it. `set_tex_fetch_args` passes
    it as the `da` operand of every sample/gather/LOD intrinsic.
  - At `6fb0c1013b3` (2017-09-13), `src/gallium/drivers/radeonsi/si_shader_tgsi_mem.c`:
    lines 94-103 (`tgsi_is_array_sampler`), 1038 (`args.da = tgsi_is_array_sampler(target)`),
    1478-1497 (cube targets go through `ac_prepare_cube_coords`, then the address is packed as
    `coords[0], coords[1], coords[2]`, then the LOD for TXL). `src/amd/common/ac_llvm_build.c`
    486-566 at the same commit: `coords[2] = selcoords.id` (the V_CUBEID face) for a single cube,
    `slice * 8 + face` only for cube arrays.
  - `f931583828f` (2018-02-16, "amd/common: pass new enum ac_image_dim to ac_build_image_opcode")
    replaced this with `da = dim == ac_image_cube || ...`, the rule LLVM's dim-aware intrinsics
    use (LLVM 18 `IntrinsicsAMDGPU.td` 588-592, `let DA = 1` around `AMDGPUDimCube`; ACO
    `should_declare_array`, mesa-ps4 `fbae286fd75`
    `src/amd/compiler/instruction_selection/aco_instruction_selection.h:223`).
  - So for three and a half years radeonsi, the OpenGL driver for GFX6-8 (SI, CIK including GFX7,
    VI), sampled every non-array cube map with DA clear and address `(sc, tc, face[, lod])`. Cube
    sampling was exercised by piglit, dEQP and the GL CTS on that hardware. If DA clear dropped
    the face or shortened the address, every cube texture in GL applications would have read
    face 0 or taken the face as the LOD.
  - radv at the same time (`ac_nir_to_llvm.c:4290` at `6fb0c1013b3`) set DA for cubes. Both
    drivers produced correct images, which is consistent with the face being read either way.
- radeonsi set DA for cube *image* operations (`tgsi_is_array_image`, which includes
  `TGSI_TEXTURE_CUBE`, line 105 at `6fb0c1013b3`) and for cube arrays. These forms with DA clear
  have no public evidence.

## Semantics adopted

For a TYPE 11 T# whose view is exactly one cube at slices 0..5 (`BASE_ARRAY` 0, `LAST_ARRAY` 5),
a sample with explicit LOD or LOD zero (`image_sample_l`, `image_sample_lz`, including their
`_c`/`_o` variants subject to the existing shaped-route feature checks) with DA clear reads the
same registers as with DA set: `x, y, face_id` and then the explicit LOD register, if any. The face
is the third register. Within the evidence the face is one V_CUBEID produces, 0..5.

Not established or not supported, and so not admitted:

- Implicit-LOD samples, bias/clamp forms, explicit gradients (`_d`/`_cd`), LOD queries, and
  derivative-dependent gathers with DA clear: refused by opcode name with
  "MIMG cube T# without DA: implicit LOD across faces". This is an opcode-level restriction,
  including a single-level view or a sampler without mip filtering. Explicit gathers retain
  their existing shaped-route refusal. See Review 1 below.
- `image_load`/`image_load_mip` on a cube with DA clear: refused by name ("MIMG cube image_load
  without DA ..."). The DA-set cube load was already refused (no native cube fetch).
- A cube array view, or a one-cube view that does not start at slice 0, with DA clear: refused by
  name ("... on a view other than one cube at slices 0..5 (slice part unmeasured)"). 8.2.5 suggests
  the slice part becomes zero, but how the face survives that is not documented.
- A `face_id` outside [0, 6) at run time (after the documented finite-coordinate conversion): the
  invocation stops with `Fault::ImageCoordinate`, so the draw is discarded and reported. With DA
  set, the existing route clamps `floor(face_id)` to [0, 8 * cubes - 3]. With DA clear the hardware
  could clamp the same way or drop the slice part (`face_id & 7`). The evidence does not
  distinguish them, so neither rule is guessed.

## Implementation

- `graphics/gcn-spirv/src/image/mod.rs`: the blanket refusal is replaced by `cube_without_da`
  (static admission per catalogue T#, with the sources above in its comment). `body_count` was
  already `3` for TYPE 11 under either DA, which matches table 8.9 and radeonsi's address packing.
  `shaped::sample` now receives DA.
- `graphics/gcn-spirv/src/image/shaped.rs`: with DA clear on a cube, a live invocation whose
  converted `face_id` is outside [0, 6) faults with `ImageCoordinate` before sampling. Otherwise
  the DA-set route is used unchanged (face from `floor(face_id)`, direction rebuilt from the face
  table, native Vulkan cube view, seamless).
- `graphics/gcn-spirv/src/abi.rs`: the `ImageCoordinate` doc lists both uses (`get_resinfo` mip
  past LAST_LEVEL, the cube face here); the bit was already emitted by `info.rs`.
- CPU interpreter (`graphics/gcn/src/interp/texture.rs`): its software texture unit models 1D/2D
  views only. It refused DA set, and its backends happened to refuse cubes. It now refuses TYPE 10
  and 11 explicitly ("software texture 3D/cube T#"), because these send a third address register
  under either DA and the 2D model would have read `face_id` (or `z`) as the LOD. The interpreter
  has no cube sampling with DA either; that is unchanged.

## Tests

- `runtime/src/shader_shaped_tests.rs`:
  - `shaped_routes_refuse_unadmitted_features_and_never_fall_back_to_software`: DA clear on a
    two-cube array, on a one-cube view at slices 6..11, and `image_load` on one cube refuse by
    name.
  - `shaped_forms_translate_to_one_native_sample_without_software_levels`: `image_sample_l`
    and `image_sample_lz` on one cube with DA clear translate to one native sample. Implicit
    `image_sample` remains covered with DA set only.
  - `shaped_gpu_cube_face_selection_orientation_and_seams` (ignored, headless Vulkan; passed on
    MoltenVK on the Mac): the six directions on one cube with DA clear give the same texels as the
    DA-set route, tiled and linear. `face_id` -1, 6 and 8 with DA clear set the `ImageCoordinate`
    fault bit. The other shaped GPU tests still pass.
- `runtime/src/shader_route_tests.rs`: `render_flags_supported` returns the draw's fault mask;
  `render_pixels_supported` still asserts that it is zero.
- `gcn/src/interp/texture.rs`: `cube_and_volume_t_sharps_refuse_without_da_instead_of_reading_face_id_as_lod`.

Celeste: the r25 (8 frames, 14 distinct programs) and r26 (12 frames, 12 programs) captures
compile to byte-identical SPIR-V and identical key maps before and after the change (26/26
modules, 26/26 key files). Celeste has no cube T#, so this holds by construction as well.

## Measurement for the unadmitted part (not run)

The refused forms can be measured with mesa-ps4 (RADV on a retail PS4, GFX7), without a console
change on our side:

1. Probe build of mesa-ps4 (not upstreamed): an environment switch in ACO instruction selection
   (`aco_select_nir.cpp`, where `da = should_declare_array(dim)` is computed for `nir_tex_instr`)
   that clears DA for `ac_image_cube`, and a second switch in the cube path of
   `ac_nir_lower_tex_coords` that replaces the computed face coordinate by a push-constant float,
   so the probe controls `face_id` directly while `x, y` stay the V_CUBESC/TC values plus 1.5.
2. Images: 4x4, two levels, RGBA8, where texel (level, slice, face) holds
   `(slice * 8 + face, level, 0xa5, 0x5a)`. Views: one cube at layers 0..5; a cube array of two
   cubes (layers 0..11); a cube view at layers 6..11 of the same image.
3. Fragment shader, one pixel per case: `textureLod(samplerCube or samplerCubeArray, dir, 0)` at
   a face centre, with the overridden `face_id` in {0, 3, 5, 5.5, 6, 7, 8, 13, -0.5, -1}, DA clear
   and DA set; plus `imageLoad` on an `imageCube` with DA forced clear (same ACO switch for image
   ops).
4. Read back the pixels. The red channel names the slice and face the texture unit used. The
   answers decide: clamp versus `face_id & 7` for out-of-range faces, whether BASE_ARRAY is added,
   whether a cube array with DA clear reads slice 0, and whether cube loads read the face.

Until then these forms stay refused or faulting.

## Effect on the title

The three cube mip-filter shaders no longer stop at compile. In ln20 the EXEC gate
(`skipped_graphics_exec_branch`) refuses them before compilation, so that gate is now their next
blocker (LN20 diagnosis section 2).

## Review 1 fix

Review `/private/tmp/op-s37/s35-cube-review1.txt`, base HEAD `ac6b70a9`, branch
`port/s35-cube-no-da`. The P1 is addressed by reducing admission to explicit-LOD and LOD-zero
sample forms. Little Nightmares uses `image_sample_l`, which retains admission.

- `image/mod.rs::cube_without_da` rejects operations without explicit LOD or LOD zero before
  address reads, derivative setup or shaped sampling. The error retains the instruction name
  and says "MIMG cube T# without DA: implicit LOD across faces". The check precedes the
  shaderResourceMinLod capability check so clamp forms receive the cube diagnostic too.
  The one-cube/slices-0..5 and runtime face-range checks remain in effect. Compare/offset
  variants of explicit samples pass this LOD check but retain the existing independent
  shaped-route restrictions; this revision adds no comparison or offset support.
- `shader_shaped_tests.rs` checks every decoded implicit sample, bias, clamp, fine/coarse
  gradient, comparison/offset variant, implicit gather variant, and LOD query. Each refuses
  by opcode and the cube diagnostic both on a single-level/no-mip setup and a 128x128,
  levels-0..7 cube. Explicit sample comparison/offset variants retain their feature refusals.
  The successful DA-clear translation table now contains only `image_sample_l` and
  `image_sample_lz`. DA-set implicit sample coverage remains.

Celeste validation used `/private/tmp/op-s37/ln16b-captures-main.rs` and the read-only external
r25/r26 captures, following `S35-LN14-SMALL-HANDOFF.md`. A temporary external harness added
the live shader-program admission check (`draw::validate_program`) for every encountered
shader before deduplication. Fresh baseline compilation used an external source archive of
local main `f329cb9f`, with the same ABI/options as the fixed branch:

- r25: 8 frames, 14 distinct programs; r26: 12 frames, 12 distinct programs.
- **26/26 SPIR-V modules, 26/26 specialization key files, and 490/490 shader-program admission
  records are identical.** All programs compile and retain admission. Compilation keys are
  also asserted unchanged before/after compilation in each run.
- Evidence: `/private/tmp/op-s37/cube-review1-celeste-comparison.json`,
  `cube-review1-celeste-main.log`, `cube-review1-celeste-after.log`, and directories
  `cube-review1-celeste-{main,after}`. Temporary hooks were removed; no captured bytes or
  disassembly entered the repository. GPU pipeline creation/rendering was not verified.

Rust validation ran as `rtk cargo test --offline` in the respective crate directories with
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`, `RUSTC_WRAPPER=`, `CC=/usr/bin/false`,
`CXX=/usr/bin/false`, and its own `CARGO_TARGET_DIR=/private/tmp/op-s37/cube-review1-target`.

- Regression-before: temporarily restoring HEAD's original `image/mod.rs` makes
  `cube_without_da_refuses_implicit_lod_forms_by_name` fail (1 failure). The fixed version
  passes. Log: `cube-review1-regression-before.log`.
- Focused shaped suite (`--lib routes::shaped::`, `OPGPU_SYNTHETIC_VALIDATE=1`): **8 passed,
  6 ignored**, including native `_l`/`_lz` translation and spirv-val validation.
  Log: `cube-review1-shaped-final.log`.
- Full runtime (`--no-fail-fast`): **538 library passes, 8 failures, 33 ignored**; all other
  suites pass (366 tests, including draws 145, execution 73, compute 35,
  compute_images 22, and display 10). The failures are the seven colour-block tests that
  cannot create a Vulkan instance (`ERROR_INCOMPATIBLE_DRIVER`) and
  `vhost::tests::profile_sync_logs_rejections_once`, matching the previously documented
  environment/baseline failures. Both groups also reproduce on untouched main `f329cb9f`:
  the colour-block group has 12 passes/7 failures, and the named vhost test fails.
  Logs: `cube-review1-runtime.log`, `cube-review1-main-colour-block.log`, and
  `cube-review1-main-vhost.log`.
- `gcn-spirv --lib --test errors`: **24 passed**, no failures.
  Log: `cube-review1-gcn-spirv.log`.
- Touched-file rustfmt checks and `git diff --check` pass.

Beads tracking remains unavailable: `bd prime`, `bd search cube`, and the attempted
`bd create` report `openat LOCK: operation not permitted` on the shared store; the workspace
gate is also outside the writable worktree. No beads were closed or synchronized.
No commits, pushes, VMs, or C compilation/linking were performed.
Cleanup verified: `cube-review1-target` and the temporary main source archive were deleted
from `/private/tmp/op-s37/`. The pre-existing ignored `gcn-spirv/Cargo.lock` was preserved.
Four files remain uncommitted at HEAD `ac6b70a9`; the supervisor can review `git diff`.

## Pre-existing on main

Yes: local `main` at `f329cb9f` uses the same `shaped::implicit_lod` for DA-set cube samples.
`image/mod.rs` calls `shaped::sample` for shaped hardware images; `image/shaped.rs::sample`
calls `implicit_lod` when implicit mip selection needs a quad. That function differences
`q.xy` and scales by the face extents without retaining the neighboring face IDs or
transforming them into a common face space. Inspection of main confirms this predates the
DA-clear admission change; the DA-set path is outside this revision's scope.

The reviewer's +X/+Z seam example uses directions `(1, 0, 0.999)` and `(0.999, 0, 1)`.
Their independently projected X coordinates are approximately `1.0005` and `1.9995`.
Subtracting those coordinates on a 128x128 cube yields roughly 128 texels and LOD 7,
although their separation projected onto a common face is only 0.128 texels and should
select mip 0. The resulting blurred seam raises no fault. This describes the existing
calculation and the reviewer's example, not a new GPU measurement. Supporting implicit
cube LOD requires preserving face information and transforming derivatives across faces.


## Review 2 fix

Review `/private/tmp/op-s37/s35-cube-review2.txt`, base HEAD `e8c79182`, branch
`port/s35-cube-no-da`. The reported P1 allowed a DA-clear cube sample compiled
for slices 0..5 to reuse that translation for slices 6..11, even though the
shifted view refuses on a cold cache.

- `image/resource.rs::Resource::cube_without_da_view` is the shared predicate
  for the established TYPE-11/slices-0..5 admission domain. Both
  `image/mod.rs::cube_without_da` and `Resource::structural_key` use it.
- The existing cube classification word keeps its cube-array bit and adds a
  bit for views outside that domain. A shifted single cube therefore cannot
  hit an entry compiled for the first cube. Views outside the domain still
  reach the existing named compiler refusal; no new semantics are admitted.
  The key still treats addresses, dimensions and backing depth as parameters.
  Non-cube keys and first-cube keys retain their previous representation.
- `draw_cache.rs::cube_without_da_translation_cache_preserves_view_admission`
  exercises the production cache with authored `image_sample_l` and
  `image_sample_lz` shaders, DA clear and identical native routes. It compiles
  the first cube of a two-cube resource, then verifies an actual shared-Arc
  cache hit for a differently sized, three-cube resource with the same view
  domain. Changing the view to slices 6..11 or 0..11 must refuse identically
  with warm and cold caches and must not increment the hit/compiled counts.
  Returning to the original view still hits the original module.
- Regression-before: the new cache test fails against the original production
  code because the shifted view returns the cached module. The same test
  passes after the key fix. Evidence: `cube-review2-regression-before.log`,
  `cube-review2-regression-before-raw.log`, `cube-review2-regression-after.log`
  under `/private/tmp/op-s37/`.

Audit of other T#-dependent admissions on `Translations::compile_profiled`:

- `textures::discover` constructs admitted `Resource`/`Sampler` catalogues
  before translation lookup. Descriptor shape/ranges, legal format/tiling,
  mip limits, pitch and memory bounds are checked by `Resource::new` for each
  descriptor; raw descriptor equality remains a per-execution GPU guard.
- TYPE, raw descriptor length, component width/count, numeric conversion,
  swizzle, BASE_LEVEL/LAST_LEVEL, host format and addressing-plan structure
  already participate in `Resource::structural_key`. This covers coordinate
  spans, GET_RESINFO's base-zero 1D/2D restriction, derivative/mip requirements,
  integer filtering and shaped/host-only software refusals. Catalogue lengths
  and per-site ordering are part of `AbiKey.images`.
- Native planning runs per draw before lookup. Descriptor-dependent native
  admission, including host formats, volume/cube restrictions, min-LOD and
  native-gradient/anisotropy restrictions, selects routes and typed refusal
  reasons stored in `AbiKey.native_images` and `native_reasons`. Numeric
  parameters that change those decisions therefore cannot reuse a conflicting
  route. Sampler filtering/address modes and anisotropy presence are also keyed.
- Opcode/DA/DMASK and register restrictions follow the keyed program and launch;
  the device MinLod check already precedes cache lookup. No other missing
  T#-dependent admission domain was found in the sampled-image, advanced-image
  or GET_RESINFO paths. No additional admission rule was changed.

Rust validation uses `rtk cargo test --offline` with
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, `CXX=/usr/bin/false`, and its own
`CARGO_TARGET_DIR=/private/tmp/op-s37/cube-review2-target`.
The focused cache suite passes **8 tests**; the shaped-image suite with
`OPGPU_SYNTHETIC_VALIDATE=1` passes **8 tests**, with 6 GPU tests ignored.
Evidence: `cube-review2-cache.log` and `cube-review2-shaped.log`.

- Full runtime `--no-fail-fast`: **539 library passes, 8 failures, 33 ignored**;
  all other suites pass (**366 tests**, including draws 145, execution 73,
  compute 35, compute_images 22 and display 10). The eight failures are the
  seven colour-block Vulkan instance failures (`ERROR_INCOMPATIBLE_DRIVER`)
  and `vhost::tests::profile_sync_logs_rejections_once`, matching the failures
  already reproduced on untouched main in Review 1. No new failure remains.
  Log: `cube-review2-runtime.log`.
- `gcn-spirv --lib --test errors`: **24 passed**, no failures.
  Log: `cube-review2-gcn-spirv.log`.

Celeste validation followed `S35-LN14-SMALL-HANDOFF.md` using
`ln16b-captures-main.rs` plus the same per-shader `draw::validate_program`
admission check as Review 1. Baseline compilation used a fresh external source
archive of untouched HEAD `e8c79182`, with identical ABI/options.

- r25: 8 frames, 14 distinct programs; r26: 12 frames, 12 distinct programs.
- **26/26 SPIR-V modules, 26/26 specialization key files, and 490/490
  shader-program admission records are identical.** All programs compile and
  retain admission, and actual compilation keys remain unchanged by compilation.
- The freshly compiled HEAD baseline also matches all files from Review 1's
  untouched main `f329cb9f` comparison. Evidence under `/private/tmp/op-s37/`:
  `cube-review2-celeste-comparison.json`,
  `cube-review2-celeste-prior-main-comparison.json`,
  `cube-review2-celeste-{main,after}.log`, and output directories
  `cube-review2-celeste-{main,after}`.
- Temporary capture/admission hooks were removed. No captured bytes or
  disassembly entered the repository. GPU rendering/pipeline creation was not
  exercised by the capture comparison.

Touched-file rustfmt checks (`skip_children=true` to exclude untouched modules)
and `git diff --check` pass. The existing unused `import_gpu` warning remains.
Beads lookup/creation remains blocked by `openat LOCK: operation not permitted`
on the shared store; its workspace gate is outside the writable worktree.
No bead was closed or synchronized. No commits, pushes, VMs, or C
compilation/linking were performed.

Cleanup verified: `/private/tmp/op-s37/cube-review2-target` and the temporary
`cube-review2-main-src` archive were deleted. The pre-existing ignored
`gcn-spirv/Cargo.lock` was preserved. Four files remain uncommitted at HEAD
`e8c79182` for supervisor review.
