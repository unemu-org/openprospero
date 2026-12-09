# S35: gather, explicit gradients and instruction LOD clamps

2026-12-08; `port/s35-gather4`, based on `1b2c8c77`. Graphics/recompiler work;
compute admission is unchanged. No console kernel, captured shader bytes or Sony
binaries were used as implementation sources or added to the repository.

## Result and measurement

The graphics compiler recognizes all 48 requested additional MIMG names: 24
`image_gather4*`, 16 explicit-gradient sample forms (including their clamps), and
eight remaining sample clamp forms. The existing 19 MIMG operations keep their
lowering. Recognition is not blanket admission of every texture format/view.

The coverage harness was copied from `tools/gcn-coverage` into this worktree and
left uncommitted. Its original contents are restored after the feature experiment.

| MIMG, of 92 | Before | After, original harness | After, MinLod-enabled harness |
|---|---:|---:|---:|
| Recompiler | 19 | 43 | 67 |
| Draw | 19 | 43 | 67 |
| Interpreter | 76 | 76 | 76 |
| Compute | 4 | 4 | 4 |
| Harness errors | 0 | 0 | 0 |

The original harness supplies neither a device nor `shaderResourceMinLod`.
Its 24 clamp forms therefore refuse with the instruction's name and
`shaderResourceMinLod is unavailable`. For the capability-positive experiment,
only the temporary harness was changed: `StateAbi.image_min_lod = true` and
`GraphicsAbi::with_shader_resource_min_lod(true)`. No format, operand, input
initialization or graphics gate was relaxed. Both measurements use
`ISA_COVERAGE_ONLY=image`; that selects the complete 92-opcode MIMG table.
These are compiler/admission counts, not hardware execution counts.

Evidence outside the repository:

- `/private/tmp/op-s37/gather4-before.{log,md}`
- `/private/tmp/op-s37/gather4-after.{log,md}`
- `/private/tmp/op-s37/gather4-after-minlod.{log,md}`

Run from `graphics/runtime` with `RUSTC_WRAPPER=`,
`RUSTFLAGS='-C link-arg=-fuse-ld=lld'`,
`CARGO_TARGET_DIR=/private/tmp/op-s37/gather4-target`, and
`CC=/usr/bin/false CXX=/usr/bin/false`:

```sh
ISA_COVERAGE_ONLY=image ISA_COVERAGE_OUT=/private/tmp/op-s37/gather4-after.md \
  cargo test --offline --lib isa_coverage -- --ignored --nocapture \
  --exact isa_coverage_tests::isa_coverage
```

## Public contract

The [Sea Islands ISA, revision 1.3](https://docs.amd.com/v/u/en-US/sea-islands-instruction-set-architecture_0),
sections 8.2.3–8.2.4 and tables 8.9–8.10, establish consecutive operands in the
order offset, bias, comparison reference, explicit gradients, coordinate body,
then LOD/clamp. Slopes occupy two, four or six words for one, two or three spatial
axes; array indices do not add slopes. `_d` has pixel LOD; `_cd` has quad LOD.
Packed offsets are signed six-bit X/Y/Z fields at bit positions 0/8/16. The
existing DA, resource TYPE, R128 and register-allocation rules remain in force.

[Mesa's image lowering](https://raw.githubusercontent.com/chaotic-cx/mesa-mirror/main/src/amd/llvm/ac_nir_to_llvm.c),
`visit_tex` and `lower_gather4_integer`, supplies two details missing from the
ISA prose: gather DMASK must be 1/2/4/8 and chooses a component, while all four
VGPR results are written; GFX6–GFX8 integer gathers force point coordinate
selection. This implementation consequently omits the half-texel subtraction
for UINT/SINT gathers. It does not apply Mesa's API-to-hardware coordinate repair
again to an already encoded GCN instruction. TRUNC_COORD and other previously
unadmitted sampler controls remain refused.

The guide's table 8.10 describes `_CL` as an upper clamp. That conflicts with the
requested MinLod contract and Mesa's actual lowering:
[`ac_build_image_opcode`](https://raw.githubusercontent.com/chaotic-cx/mesa-mirror/main/src/amd/llvm/ac_llvm_build.c)
places `min_lod` after coordinates and selects the `.cl` intrinsic suffix. The
implementation follows that lower-bound contract, then applies the existing
sampler/resource limits. This discrepancy is recorded rather than hidden.

The [SPIR-V image operand and instruction definitions](https://registry.khronos.org/SPIR-V/specs/unified1/SPIRV.html)
provide `Grad`, `MinLod`, `OpImageGather` and `OpImageDrefGather`. Native gradient
samples use `OpImageSampleExplicitLod Grad`; depth samples use its Dref form.
Clamp-capable native samples additionally declare capability `MinLod` and supply
its operand. The Vulkan device queries and enables `shaderResourceMinLod` only
when advertised. Missing support refuses before compilation and on translation
cache hits. Existing compilation keys remain unchanged for old shaders.

Core gathers read the base level. The
[AMD gather bias/LOD extension](https://github.khronos.org/SPIRV-Registry/extensions/AMD/SPV_AMD_texture_gather_bias_lod.html)
changes this behavior and requires extension-specific support; it is not assumed
here. Multilevel gathers use the exact texture unit where it has a decoder.
A BC/packed format without a matching native route refuses by name.

## Lowering and boundaries

Gather uses a 2x2 footprint and returns `(x,y+1), (x+1,y+1), (x+1,y), (x,y)`.
All taps are fetched, including taps that a bilinear sample would omit for a
zero weight. DMASK selects the post-T#-swizzle channel, not a result write mask.
Comparison is performed separately on every tap. Border replacement follows
missing-component defaults and precedes swizzle, as in the existing exact unit.
Point/linear XY filter controls do not turn gather into interpolation. Gather
selects a single nearest mip and never blends four-texel results between mips.

All explicit gradients are read before any destination write. The exact route
uses the existing footprint/log-LOD arithmetic, sampler bias/clamps, address
modes and texel decoder. Ordinary explicit `_d` sampling needs no implicit quad
and works in admitted per-lane control flow. `_cd` snapshots the supplied slopes
for the quad before descriptor-dependent control flow. It requires a complete
quad and identical slope words across its members: the public guide does not
specify how conflicting per-pixel supplied slopes select the quad LOD. Incomplete
quads fault `ImageQuad`; conflicting slopes fault `ImageLod`. Per-lane control
flow for coarse gradients remains a named refusal. Dimension-specific snapshots
keep a smaller view's coordinate body out of a larger view's gradient span.

Native gradients use the existing numeric views, normalized coordinate conversion
and Vulkan sampler ownership. They require matching min/mag filters, admitted
address modes, no instruction texel offset or bias, no sampler bias/lower clamp,
and an expressible upper range. Dynamic offsets need the selected mip's texel
size: adding an offset divided by base-level size to a gradient sample would be
incorrect. Such forms keep the exact route for unpacked formats and refuse for
BC/packed formats. Ordinary clamp samples can derive Grad from the already
captured fine quad; bias-plus-clamp keeps the exact LOD route.

Unpacked linear gradient/clamp samples retain exact shader filtering, including
`DISABLE_LSB_CEIL` weight quantization and FP32 intermediate rounding. This also
applies to linear depth comparison; Dref Grad/clamp uses point XY filters. The
BC/packed formats retain their hardware-only filtering profile. Native `MinLod`
operands are clamped to `[0, min(sampler MAX_LOD, LAST_LEVEL)]`, or `[0, 0]` when
mip filtering is disabled, before emission so they cannot exceed Vulkan's
effective upper limit.

| Resource/view | Newly admitted route |
|---|---|
| Plain 2D unpacked | All 48 names, subject to feature and existing numeric/sampler admission; native gather/Grad when expressible, exact fallback otherwise |
| Plain 1D unpacked | Gradient/clamp sampling with two slopes and one coordinate; gather refuses as an invalid GFX7 shape |
| Scalar 32-bit FLOAT, one mip, selected physical R | Real D32 snapshot plus comparison sampler: Dref gather; Dref Grad/clamp with point XY and no offsets; exact linear comparison otherwise |
| Plain BC1–BC7 / 2_10_10_10 | Base-mip gathers, including offset/comparison/bias/LOD forms; representable native Grad and ordinary clamp sampling; no software decoder |
| Multilevel BC/packed | Native Grad and ordinary clamp with an expressible sampler; multilevel gathers, gradient offsets, comparison gradients and bias clamps refuse |
| Arrays, cube, volume, nonzero BASE_LEVEL | New operations refuse explicitly; existing shaped operations retain their routes |

A native comparison operation is never issued against a colour view. The D32
route snapshots the existing scalar float bits using the common packed cache,
checks float-special values, uses depth copy/view/barrier aspects and keys the
sampler's comparison function. Other formats use a colour gather plus explicit
comparison, or the exact unit. Device-format rejection falls back only where a
software decoder exists. New image operations initialize the device before
native planning so even their first draw uses actual format capabilities.

## Validation

All authored modules use SPIRV-Tools validation. The 48-name matrix covers masks,
aliases, feature refusal and destination spans. Additional tests cover exact 1D
source spans/R128, explicit derivatives under per-lane control flow, native
`Grad | MinLod`, BC route refusal, real Dref image declarations and samplers,
depth copy aspects, and feature admission before cached translation results.

- GCN-SPIR-V image suite: 19 passed, eight ignored, with the pre-existing point
  helper-count assertion excluded (`gather4-images-final.log`). The full suite
  was also attempted (`gather4-spirv-full.log`): GPU prerequisites fail at instance
  creation; the known point-helper count and flow-props translated-count
  assertions also fail. Their unchanged-base reproductions already exist in
  `iblod-baseline-point.log` and `iblod-baseline-flow.log` beside these logs.
- Runtime shader shape/native tests: 61 passed, 16 ignored in the final
  shape run; focused final host (eight passed) and cache tests also pass. The full runtime
  library run has 491 passed, eight failed, 31 ignored. Its seven colour-block
  driver failures and profile-log line-count failure match the prior unchanged
  base run `iblod-baseline-runtime.log`.
- Vulkan library: 240 passed, 16 ignored (`gather4-vulkan-final.log`).
- GPU numerical tests were attempted for exact gather/gradients, native versus
  exact pixels, and D32 Dref versus exact comparison. Default loader and explicit
  MoltenVK attempts fail before execution with `ERROR_INCOMPATIBLE_DRIVER`.
  Numerical GPU results and frame-rate effects are therefore unmeasured.
- External Celeste r25 (eight captures, 14 shaders) and r26 (12 captures,
  12 shaders): all 26 SPIR-V modules and 26 specialization-key records are
  byte-identical to the starting revision. Private artifacts and the SHA-256
  manifest stay in `/private/tmp/op-s37/gather4-celeste-*` and
  `gather4-celeste-parity.json`. The temporary capture-test module is removed.

No VM, C/C++ build, commit, push or architecture/ADR edit was performed. Beads
operations cannot open the shared database under this worktree's sandbox
(`openat LOCK: operation not permitted`); no issue was closed or updated.
