# S35 ln21: instanced VS/PS draws and images in the vertex shader

2026-12-09. Target implementation on `port/s35-instancing` (based on `main` f329cb9f). No
architecture or ADR files changed. No pushes, VMs, board jobs, private captures or Sony bytes in
the repository.

## Evidence (Little Nightmares, ln21 log, read-only)

`bc250:~/op-private/s35-ln21/opgpu-backend.log` refuses 73 draws as `skipped_draw_class` and 88 as
`skipped_images_vertex_stage`. The first-occurrence lines and the kept discovery records give
these shapes (the instanced submits were not IB-captured):

| refusal | shape | where |
| --- | --- | --- |
| `skipped_draw_class` | `DRAW_INDEX_2`, 6 indices, triangle list, `NUM_INSTANCES` 2, 3, 8, 64, `VGT_SHADER_STAGES_EN` 0 | ctx 3, 21 per 3D frame (first in submit 523) |
| `skipped_draw_class` | `DRAW_INDEX_AUTO`, 6 vertices, triangle list, `NUM_INSTANCES` 32400 | ctx 3, submit 969 |
| `skipped_draw_class` | `DRAW_INDEX_AUTO`, 2500 points (primitive type 1), one instance; its VS has 16 `image_load`, an `image_store` and a loop | ctx 2 (stays refused: point list, VS store, loop) |
| `skipped_images_vertex_stage` | `DRAW_INDEX_2`, 3 indices; VS 0x8843fc400 / 0x884bfcd00 calls its fetch shader, then `image_load_mip` dmask 1 (no sampler); discovery stopped at `skipped_image_descriptor_call` | ctx 3 |

The instanced draws have no ES/GS (`VGT_SHADER_STAGES_EN` 0 reaches `run_inner` only). The kept VS
records show `VGT_INSTANCE_STEP_RATE_0/1` = 1/1.

## What `main` did

- `run_inner` admitted only `NUM_INSTANCES` 1 (`instances == 1` in the draw class), for indexed and
  auto draws alike. The VS ABI returned 0 for every instance VGPR, and the draw recorded
  `vkCmdDraw(count, 1, 0, 0)`. The Vulkan backend already carried an instance count, but the
  export prepass refused `instances != 1`.
- The GS path (`gs.rs`) already runs instanced ES/GS draws on the CPU: every primitive once per
  instance, the ES VGPRs `InstanceID / VGT_INSTANCE_STEP_RATE_n`, refusals
  `skipped_gs_missing_step_rate` and `skipped_gs_step_rate` (zero). Its copy draws have one
  instance. Nothing changes there.
- Any VS with an image instruction was refused as `skipped_images_vertex_stage` before discovery.
  Discovery also refused every program with a call (`skipped_image_descriptor_call`), so a VS with
  a fetch shader could not have reached it anyway.

## Instancing (admitted)

The VS input VGPRs follow the launch model `opgpu_drawstate::launch::vertex` (already on main):
`v0` VertexID, `v1` InstanceID / StepRate0, `v2` PrimitiveID or (when `VGT_PRIMITIVEID_EN` is
clear) InstanceID / StepRate1, `v3` InstanceID, `VGPR_COMP_CNT + 1` of them loaded.

- The draw records `vkCmdDraw(count, NUM_INSTANCES, 0, 0)`. `firstInstance` is 0, so Vulkan's
  `InstanceIndex` is the instance number from 0, like the GCN instance id of a direct draw.
- The VS reads `v3` as `InstanceIndex` and `v1`/`v2` as `InstanceIndex / rate` (integer
  quotient). Rates are SPIR-V constants and part of the translation key (`AbiKey::instancing`).
  A rate of 1 emits no division.
- Export prepass (cached vertex mode): the compute dispatch has one row per instance
  (`GlobalInvocationId.y` is the instance, `vkCmdDispatch(groups, instances, 1)`), and the records
  are instance-major: record `instance * count + vertex`, `count` from push word 36. The graphics
  VS reads them back with `InstanceIndex`. The prepass is used for `count * instances >= 4096`; it
  is skipped beyond 65535 instances (Vulkan's guaranteed `maxComputeWorkGroupCount[1]`), where the
  direct wrapper runs the same instances.
- Budget: the 64 MiB per-draw geometry budget counts the exports of every instance
  (`count * instances * 84` bytes plus the shared index stream), so the 32400-instance draw
  (194 400 exports, about 16 MiB) is admitted.
- Fetch shaders need nothing new: they are guest code that indexes vertex buffers with whichever
  VGPR they choose (`v0`, `v1`, `v2` or `v3`), so every per-instance step-rate fetch mode is exact
  once the VGPR values are.

Single-instance draws are unchanged: no `InstanceIndex` variable, the same constants 0, and the
key field hashes nothing (`Instancing(None)` writes no bytes), so `structural_abi` and the other
specialization fingerprints keep their values. `specialization_fields` lists `instancing` only for
instanced draws.

### Stored corners (rebased on `0171bbce`)

Draws over the varying limit (and RECTLIST) pass a flat varying `first`, the record index of
the host triangle's corner 0, and the PS reads records `first + k` itself. The PS has no
instance index, so the instanced VS passes `instance * count + first`: the same instance-major
offset its own records use. RECTLIST's provoking record (`first - first % 6`) stays inside the
instance's block, because `count` is a multiple of 6 there. The prepass budget for stored
records counts every instance. An instanced draw with stored corners above 65535 instances has
no prepass rows to hold its records and is refused as `skipped_stored_corner_instances`.

## Instancing (refused, named)

- `skipped_instance_step_rate_missing`: an instanced draw whose VS launch loads a step-rate VGPR
  (`v1`; `v2` with `PRIMITIVEID_EN` clear) while that `VGT_INSTANCE_STEP_RATE_n` was never
  written. Conservative: a loaded but unread VGPR also counts.
- `skipped_instance_step_rate_zero`: the same register is 0. The quotient by zero is not
  documented; shadPS4 substitutes 0, an emulator choice, not a hardware fact.
- Unchanged: predicated draws, indirect draws, other primitive types, `PA_CL_VS_OUT_CNTL != 0`
  (a VS-written render-target index, `skipped_PA_CL_VS_OUT_CNTL_exports`), and the GS path's own
  rules.

## Images in the vertex shader (admitted)

- The VS takes the PS image route. It already had its own descriptor set (set 0) in the pipeline
  layout and in the SPIR-V declarations; the set layout now also lists the compute stage, and the
  export prepass binds the texture sets at the compute bind point, so the prepass (which runs the
  guest VS) reads the same images. Vulkan allows sampled images in vertex and compute shaders
  without a device feature; texture uploads and their barriers already used `ALL_COMMANDS`.
- Descriptor discovery continues across `s_swappc_b64`: the callee runs in place and returns to
  the next block (cfg `check_call`), so every SGPR none of the program's subroutines writes keeps
  its value; the ones a subroutine writes (`cfg::exec::scalar_writes`) and the saved return pair
  become unknown. A subroutine with its own image instruction keeps the call refusal. The
  host-read probe for pending descriptor words uses the same rule.
- `image_load`, `image_load_mip` and the explicit-LOD forms need no derivatives. An implicit-LOD
  sample whose result cannot depend on the LOD (one level, equal min/mag filters, no anisotropy:
  `Operation::needs_derivatives` false) is exact too.

## Images in the vertex shader (refused)

- A form whose result depends on implicit derivatives (`image_sample`/`_b`/`_c` with several
  levels or different min/mag filters, anisotropy, `image_get_lod`, `_cd`) asks the ABI for a
  quad broadcast; the VS refuses it at translation ("graphics quads require fragment stage",
  reported as `skipped_shader_compile`). What GCN computes for an implicit LOD outside the pixel
  shader is not documented in the public Sea Islands ISA, and no other public source states it
  (radeonsi lowers such GLSL lookups to LOD 0, which is the GL rule, not a hardware one), so it
  stays refused.
- Image stores in the VS remain refused by program validation
  (`skipped_graphics_lane_or_write_slice`), as in the ctx 2 point draw.
- The ln21 PS programs of the same draws still fail on their own gaps (BCn/2_10_10_10 sampling
  without a host route, cube T# without DA); those are separate refusals.

## Sources

| Rule | Source |
| --- | --- |
| GFX6-9 VS/ES input VGPRs `(VertexID, InstanceID / StepRate0, VSPrimID, InstanceID)`, `v2` = InstanceID / StepRate1 when PrimID is off | Mesa radeonsi `si_get_vs_vgpr_comp_cnt` (`gfx/si_state_shaders.cpp`) and `declare_vs_input_vgprs` (`gfx/si_shader_args.c`), mirror `chaotic-cx/mesa-mirror` 65315b54; `launch.rs` on main |
| Step rate is an integer quotient of the instance id; v1 uses rate 0, v2 rate 1, v3 the plain id | shadPS4 `src/shader_recompiler/frontend/translate/translate.cpp` (`IDiv`), `fetch_shader.h` (`InstanceIdType`), 6e1902d9 (read only) |
| `NUM_INSTANCES` 0 is 1 | AMD Southern Islands programming guide 2.5.14 (already cited in `drawstate/src/state.rs`) |
| `InstanceIndex` = `firstInstance` + instance number | Vulkan spec, "Built-in Variables" |
| Sampled images usable in vertex/compute stages; `maxComputeWorkGroupCount[1]` >= 65535 | Vulkan spec, descriptor sets and "Required Limits" |

## Tests

CPU (`graphics/runtime`):

- `draw::host_tests::every_instance_count_reaches_index_admission_but_zero_count_stays_empty`
  (was: instanced draws refused as `skipped_draw_class`).
- `draw::host_tests::instanced_draws_read_only_the_step_rates_their_vs_loads`: no rate for a
  `v0`-only VS; missing and zero refusals before any shader read or device; `v2` rate only with
  `PRIMITIVEID_EN` clear.
- `draw::host_tests::instanced_draws_bound_every_instances_exports`: the budget counts instances.
- `draw::host_tests::instanced_vertex_modules_validate_and_single_instance_modules_do_not_change`:
  direct, prepass and cached modules with rates 1 and 4 pass `spirv-val`; keys and fields.
- `textures::tests::discovery_crosses_a_fetch_call_and_forgets_only_what_the_callee_writes`.
- `tests/draws.rs`: `instanced_fixture_modules_validate`, `vertex_image_modules_validate`,
  `instanced_step_rate_zero_is_refused_before_shaders`.

GPU (MoltenVK, `--include-ignored`):

- `instanced_draws_run_every_instance_with_step_rates`: the rectangle drawn N times with
  additive blending; the colour record is fetched with `v1` (rates 1, 2, 4, 3) or `v3` (rate
  ignored). Every pixel equals the background plus the exact sum over the instances, direct and
  through the export prepass.
- `vertex_stage_image_load_matches_vertex_colours`: a VS `image_load` after the fetch call gives
  the same pixels as the same colour from the vertex records, direct and through the prepass.
- `instanced_stored_corners_read_their_own_instance_records`: the instanced rectangle with
  stored corners forced, and with 11 parameters (over the MoltenVK corner interface, so the
  route is taken on its own), gives the exact per-instance sums; without the instance offset the
  PS read instance 0's records (R 85 instead of 187). 65536 instances with stored corners are
  refused by name. `stored_corners_route_and_modules_for_seventeen_parameters` also validates the
  instanced stored-corner VS.

## Validation (Mac, MoltenVK)

- Celeste captures r25 (8 frames) and r26 (12 frames), 26 distinct shaders: the SPIR-V and the
  specialization fields plus the `AbiKey` fingerprint are byte-identical between `main` and this
  branch (temporary harness, removed). No Celeste VS has an image instruction. For all 233 Celeste
  programs with images, discovery across calls returns the same bindings as the old discovery.
- `cargo test --no-fail-fast` in `graphics/runtime`: everything passes except the known
  `vhost::tests::profile_sync_logs_rejections_once`.
- `tests/draws.rs --include-ignored` and `graphics/vulkan --include-ignored`: the new GPU tests
  pass. The other failures (pooling, interval/host-import, private benchmarks without private
  captures, the interp-fault detail and the vulkan pooling tests) fail the same way on `main`.
  `gpu_resident_eviction_publishes_first` and
  `gpu_resident_review5_refused_admission_materializes_completed_versions` fail on both trees
  only when run in parallel with other GPU tests; they pass with `--test-threads=1`.

## Review 1 fix

2026-12-09. Review `/private/tmp/op-s37/s35-instancing-review1.txt`, original HEAD
`21fa6eb1`, worktree `s35-instancing`, branch `port/s35-instancing`. Both listed P1s
are fixed. Changes remain uncommitted; no VMs or C compilation/linking were used.

- **Callee scans:** `needs_shader_host_read` accumulates a scalar mask directly,
  without allocating a subroutine vector. It requests a callee-write summary only
  when the main program has images. Each immutable, byte-checked `Analyzed` lazily
  caches its summary in a `OnceLock`, including refusal for images in a callee.
  `Prepared` retains the combined mask for descriptor discovery during execution.
  Shader byte changes replace the analysis and its summary; preparation identity
  already includes callee identities and target addresses. Image-free shaders
  never initialize the summary, and shaders without calls never visit a callee.
  Existing current-byte reads of called programs remain necessary to detect
  pending GPU writes to executable code; their dependency cut is preserved.
- **Geometry overflow:** the shared `geometry_bytes` calculation checks the
  expanded vertex count times instances, record size plus four private index
  bytes, and the final addition of shared input-index bytes. Overflow and budget
  excess return `skipped_geometry_resource_budget` before index/shader reads or
  device creation. The same calculation budgets larger prepass records. Their
  stride is now rejected before adding four, covering the audit's additional
  `usize::MAX` stride overflow; stored records retain
  `skipped_varying_storage_budget`, other records the geometry refusal.

Product audit (runtime and Vulkan, including the branch's generated addressing):

| Product | Bound or change |
| --- | --- |
| Triangle/strip/rectangle expansion | Count is widened from u32 before expansion; at most `3 * u32::MAX` vertices, which fits u64. |
| Expanded vertices times instances times record/index bytes | All products and the final sum are checked by `geometry_bytes`. The 64 MiB limit also proves the returned count and every instance-major record index fit u32. |
| Prepass selection `u64(count) * u64(instances)` | Two u32 operands fit u64; this is only the threshold comparison, after geometry admission. |
| Vulkan export allocation `count * instances * stride` | Already two `checked_mul` operations on usize; invalid dispatch rows, groups and strides are refused before allocation. No backend change needed. |
| SPIR-V `instance * count + vertex`, stored-corner indices and `index * record_bytes` | The runtime's all-instance byte budget bounds every record, including stored corners; the final byte multiplication is u64. Position/parameter offsets are bounded by 32 parameters, record stride at most 528 bytes. |
| Index reads/streams `input * index_bytes`, `vertices.len() * 4` | Geometry admission precedes allocation and bounds shared input bytes as well as expanded output. Index elements are two or four bytes. |
| GS `primitives * instances` and `per.len() * instances` | Primitive count is at most u32::MAX, so the first u64 product fits; the existing 65536-primitive budget bounds the later usize product and index allocations. GS record/item sizes are 15 bits, with at most 1024 output vertices; ring budgets apply before use. |
| Buffer hint `records * stride + 16` | u32 record count and 14-bit descriptor stride fit u64, including padding. |
| Image parameter records and indexed parameter stride | Compiler-derived words and strides, bounded descriptor register arrays and at most 16 mip levels per resource; no packet count or instance multiplier enters these products. |

Four new CPU regressions cover the findings and audit edge:

- `image_free_probe_and_preparation_never_scan_callee_writes`: VS programs with
  and without a call; cold preparation and repeated probes leave summaries
  untouched, and the no-call probe reads only the main program.
- `image_probe_and_preparation_share_byte_checked_callee_clobbers`: fetch-only,
  scalar-writing and image-bearing callees; hits share the cached result, and
  changing one scalar destination byte invalidates the old mask.
- `huge_instanced_geometry_is_refused_before_any_guest_read_or_device`: all three
  admitted topologies, counts near u32::MAX and instance counts up to u32::MAX,
  through actual draw admission with no readable mappings. Also checks the
  prepass entry for small, large and maximum-usize strides.
- `geometry_and_prepass_budgets_include_expansion_instances_and_record_size`:
  last-admitted and first-refused instance counts for each topology and strides
  80, 96, 288 and 528, plus oversized strides through usize::MAX and both named
  refusals. The existing pending-fetch dependency and texture discovery tests
  continue to pass.

Celeste identity used the read-only r25/r26 capture-walk and temporary compiler
hook method from `/private/tmp/op-s37/S35-LN14-SMALL-HANDOFF.md`. Baseline modules
were freshly generated from this branch's untouched HEAD before production
edits, using identical ABI/options. **r25: 14/14; r26: 12/12 SPIR-V modules are
byte-identical**, as are all specialization-field maps and actual `AbiKey`
fingerprints. No shader/pipeline key inputs changed. The temporary hook was
removed; no capture bytes or disassembly entered the repository. Evidence:
`instancing-review1-{before,after,compare}.log`, corresponding before/after
directories, and the external `instancing-review1-captures.rs` under
`/private/tmp/op-s37/`.

Validation runs in the respective crate directories, offline, with
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/inst-target`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, and `CXX=/usr/bin/false`:

- Runtime `cargo test --offline --lib --tests --no-fail-fast`: all four new
  regressions and every integration suite pass (draws: 149 passed, 199 ignored).
  Library: 550 passed, eight pre-existing failures, 33 ignored. Seven cannot create a Vulkan
  instance (`ERROR_INCOMPATIBLE_DRIVER`); the eighth is
  `vhost::tests::profile_sync_logs_rejections_once` (36 versus 16). The same eight
  failures were reproduced against an external source snapshot of original HEAD
  `21fa6eb1`; no new failing test remains. Logs:
  `instancing-review1-runtime-final.log` and
  `instancing-review1-head-failures.log`.
- Vulkan `cargo test --offline --lib --tests --no-fail-fast`: **242 passed,
  zero failures, 16 ignored**. Log: `instancing-review1-vulkan.log`.
- New/changed blocks were formatted with rustfmt; unrelated pre-existing
  formatting was preserved. `git diff --check` passes. The pre-existing unused
  `import_gpu` warning remains. No GPU rendering was attempted.

Beads `prime`, `search S35`, and attempted issue creation could not open the
shared database (`openat LOCK: operation not permitted`); the workspace gate is
also outside the writable worktree. No bead was closed or synchronized.

Cleanup verified: `/private/tmp/op-s37/inst-target` was deleted after validation;
the temporary capture hook is absent and HEAD remains `21fa6eb1`.


## Rebase on main b006df2a

Rebased the four commits from `07bf5c5b` onto `main` at `b006df2a`, preserving
all four commit messages. The textual conflict was in
`graphics/runtime/src/textures.rs`: W3 added scalar-load no-fault proofs, while
instancing added descriptor discovery across fetch calls. Both paths remain:
`discover_with_loads` and `discover_across_calls`, with the combined live draw
path passing the cached callee clobber mask, dirty aliases, and optional proof
set through `discover_resident_plan_loads` into `discover_with_calls`.

Descriptor discovery continues after a call with callee-written SGPRs and the
saved return pair unknown. Scalar-load proofs **do not cross calls**: the
callee clobber mask proves register preservation, not memory effects. A forward
CFG flag marks every block reachable after a call, including joins with a path
that bypasses it. Loads in those blocks receive no draw-time proof; a W3 branch
that needs one retains its named scalar-memory refusal. Mapped loads before a
call and in call-free programs keep W3 proofs. The flag storage is allocated
only when proofs are requested and the program contains a call. Dirty-alias,
unmapped-read, unresolved-descriptor, and image-bearing-callee refusals remain.

The CPU regression
`scalar_load_proofs_stop_at_calls_and_at_joins_with_a_call_path` covers call-free
loads, loads before and after a call, a load only after a call, a conditional
call bypass joining the continuation, and dirty-alias rejection. Existing
callee-clobber and W3 compile/admission regressions also pass.

Validation used the respective crate manifests, with
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`RUSTDOCFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/instrb-target`, `RUSTC_WRAPPER=`,
`CC=/usr/bin/false`, and `CXX=/usr/bin/false`:

- Runtime `cargo test --offline --lib --tests --no-fail-fast`: library **560
  passed, eight known failures, 34 ignored**. Seven failures cannot create a
  Vulkan instance (`ERROR_INCOMPATIBLE_DRIVER`); the other is
  `vhost::tests::profile_sync_logs_rejections_once` (36 versus 16). Binary and
  integration targets: **374 passed, zero failures, 241 ignored**, including
  draws (152 passed, 201 ignored) and the existing W3 tests. Log:
  `/private/tmp/op-s37/instrb-runtime.log`.
- Vulkan `cargo test --offline --lib --tests --no-fail-fast`: **264 passed,
  zero failures, 17 ignored**. Log: `/private/tmp/op-s37/instrb-vulkan.log`.
- After adding the after-call-only regression case, the targeted runtime
  `cargo test --offline --lib textures::tests:: -- --nocapture` passed all
  **14 selected tests**. Log: `/private/tmp/op-s37/instrb-textures.log`.
- `rustfmt --edition 2021 --check graphics/runtime/src/textures.rs` and
  `git diff --check` pass. The existing unused `import_gpu` warning remains.
  No C compilation or linking, VM, stash, push, or bead closure was performed.
  The temporary target directory was deleted after validation.

Sandbox limitation: the requested `git rebase main` in the original worktree
could not create the shared Git metadata directory
`.git/worktrees/s35-instancing/rebase-merge` (`Operation not permitted`). The
rebase, resolution, documentation, and tests were therefore completed in the
isolated clone `/private/tmp/op-s37/instrb-rebase`; the original worktree and
branch remain unchanged at `07bf5c5b`. Rewritten commits are unsigned because
the sandbox also prevents access to the GPG keybox daemon. A verified bundle
at `/private/tmp/op-s37/instrb-rebased.bundle` carries the four rebased commits
for installation outside the sandbox. Beads `prime` could not open the shared
Dolt database lock (`openat LOCK: operation not permitted`), so no issue state
was changed or synchronized.
