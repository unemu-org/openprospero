# Port 8e: MIMG images, T# and S# (`op-bmr.37`)

2026-10-26; branch `port/8e-images`, base `b86dffc`. Target code in
`graphics/gcn-spirv`, BSD-2-Clause. Runtime texture discovery/integration remains
`op-xe1.9`. No architecture/ADR, beads, pins, patches, freebsd-src or console changes.
No Sony bytes were added. All new instruction streams and descriptors are synthetic.

Labels: **MEASURED** means run in this worktree, **READ** means read in the named
source, **ASSUMED** means a premise not established by a measurement here. A source's
PS4 measurement is explicitly distinguished from a measurement by this worker.

## Initial strict implementation (historical)

The sections through the original validation/Git handoff describe worker commit
`65b6879`. The supervisor validated that version on Metal in `2a72e9a` (record below).
The current filtering extension is documented at the end of this note; it supersedes
this section's nearest-only and restricted-LOD boundary. Real compositor texture
integration remains `op-xe1.9`, and the extension's GPU execution is unmeasured here.

| Instructions | Lowering |
| --- | --- |
| `image_sample`, `_l`, `_b`, `_lz` | Nearest sampling, explicit LOD/bias operands in ISA order |
| Those four with `_c` | Scalar depth comparison, all eight DEPTH_COMPARE_FUNC values; DMASK X |
| Those eight with `_o` | Runtime signed six-bit X/Y offsets at bits 0/8, including gaps; offset precedes bias/compare/coordinates |
| `image_get_lod` | Clamped X and raw Y, DMASK X/Y packed; exact axis-gradient profile below |
| `image_load`, `image_load_mip` | Integer coordinates, no S# read, out-of-range zero with no memory access |
| `s_wqm_b64` | Existing full-wave mask algebra; per-lane masks expanded through the ABI's quad broadcast |

Nineteen MIMG opcodes. All source registers precede any destination write. DMASK packs
selected components into consecutive VGPRs; inactive lanes retain their VGPRs. The
complete SGPR/VGPR spans are checked against the launch allocation, including aliases
and empty EXEC. TFE/LWE, DA, zero DMASK, query Z/W and comparison DMASK other than X
are named compile errors. GLC/SLC are cache policy, as in 8d's coherent mirror.
Gather, explicit derivatives, shader LOD clamps, stores and image atomics are named
compile errors; no store or atomic is silently dropped.

**READ:** the 8a–8d notes, the port design, chapter 09 Shaders/S11/MoltenVK/compilation
ladder, CLAUDE.md's piece-by-piece port rule, and `t5-draws.md` establish the model.
The latter reports a textured 67-dword compositor PS and a 341-dword PS with 21 samples,
one get_lod, WQM and EXEC narrowing. Neither report establishes the sampled T#/S#
formats or filtering modes. Matching an opcode inventory does not establish draw
admission or correct pixels.

**MEASURED:** instruction-line scan of the 116 self-authored `.s` files in unemups4
`6774735`, `crates/gcn/tests/corpus`: image_load 1, image_load_mip 2, image_sample 4,
sample_c_lz 2, sample_l 1, sample_lz 4, sample_lz_o 1, sample_o 1, image_store 1.
Comments and names were excluded. This is an assembly-source count, not the historical
201 binary-program coverage statistic. Loads and comparison samples are therefore in
scope. The store is explicitly refused. No dependency on that checkout enters a build.

## ABI choice and its consequences

**Choice:** software sampling and on-demand detiling in SPIR-V from the *same guest
mirror and page walk as 8d*. The runtime supplies `HostAbi::images(offset) -> Bindings`:
admitted `Resource::new(&[u32])` and `Sampler::new([u32; 4])` candidates. Their contents,
instruction site and stage/launch ABI must enter the compilation key. Constructors
validate before code generation and expose a named `AdmissionError::reason()`.

At every MIMG the shader loads its actual T#/S# SGPR words and compares them against
the admitted candidates. Four words for R128, eight otherwise; independently four
words for S# when used. The selected constant field decoding is thus specialization
on the *descriptor value*, not substitution based on its SGPR number or provenance.
An SMRD-loaded or shader-constructed descriptor works when its value is in the catalogue.
An unknown value reports `Fault::ImageDescriptor`; it never samples candidate zero.
The catalogue is capped at 32 resource/sampler combinations per site to bound expansion.

Every texel byte is read through `mem::read_bits` / `HostAbi::mem_word`, including
permission checks, cross-word reads, per-lane EXEC guards, memory witnesses and wave
fault publication. No host image, sampler, texture upload or additional VA translation
mechanism is introduced. The existing R-M1 load-after-store refusal applies; image
accesses mark `Flow::lane_fault`, preserving R-M7/barrier checks. Descriptor equality
does not assert that the texel pages are mapped: missing read permission/mapping is
still `Fault::Memory`. Out-of-range loads and border samples never read memory.

| Option | Faithfulness / MoltenVK / complexity |
| --- | --- |
| Descriptor-indexed VkImages/VkSamplers | Efficient filtering and native derivatives; needs draw-time descriptor discovery, detiling/upload, view/format translation, binding limits and lifetime management. Native filtering, coordinate precision and custom border behavior cannot be declared bit-exact with GFX7 from the sources examined. `_o` with a runtime offset also cannot simply become Vulkan SAMPLE's `Offset` operand. |
| Software sampling over the mirror (chosen) | Exact guest VA, existing format conversions and tiling oracle; no sampled-image limits or native filter/border substitutions. Runtime offsets and fixed border values are ordinary arithmetic. Cost is more SPIR-V and page walks, specialization growth, and a deliberately limited sampler/LOD profile until the texture unit's precision is established. |

This choice prioritizes a small exact addressing/filtering profile over silently
accepting host filtering. It does **not** claim that software arithmetic alone reveals
undocumented AMD precision. Named errors cover that boundary. S21's pipeline creation
ladder remains the runtime's responsibility; no register-pressure rescue was measured here.

For `op-xe1.9`, the runtime must discover candidate descriptor *values* at draw time,
admit all of them and include them in the key; mirror the required readable MAPs without
widening permissions; implement quad topology where needed; and withhold the whole
draw's output after any image/memory fault. Texture discovery, mutable descriptor-table
invalidation, memory coherence and binding real compositor textures are not implemented
by this crate change. Default HostAbi methods give named errors, so the existing runtime
does not accidentally acquire an image path.

## T#, S#, formats and tiling

**READ:** Mesa `mesa-ps4` at `fbae286fd75`, `src/amd/common/sid.h` includes the generated
`amdgfxregs.h`; the source of its fields is `src/amd/registers/gfx7.json`.
`ac_descriptors.c::ac_build_gfx6_texture_descriptor` constructs the descriptors using:

- `S/G_008F14_{BASE_ADDRESS_HI,MIN_LOD,DATA_FORMAT,NUM_FORMAT}`;
- `S/G_008F18_{WIDTH,HEIGHT}`, `S/G_008F1C_{DST_SEL_X/Y/Z/W,BASE_LEVEL,LAST_LEVEL,TILING_INDEX,POW2_PAD,TYPE}`;
- `S/G_008F20_{DEPTH,PITCH}`, `S/G_008F24_{BASE_ARRAY,LAST_ARRAY}`;
- `S/G_008F30_{CLAMP_X/Y/Z,MAX_ANISO_RATIO,DEPTH_COMPARE_FUNC,FORCE_UNNORMALIZED}`;
- `S/G_008F34_{MIN_LOD,MAX_LOD}`, `S/G_008F38_{LOD_BIAS,XY_MAG_FILTER,XY_MIN_FILTER,Z_FILTER,MIP_FILTER}`;
- `S/G_008F3C_{BORDER_COLOR_TYPE,BORDER_COLOR_PTR}`.

The implementation reuses `opgpu_drawstate::descriptor` instead of duplicating these
fields. The new oracle script reads Mesa's field locations and generates 68 zero/ones/
fixed-seed-random test records. No external checkout is needed to run those tests.
Bias is signed 6.8; LOD limits are unsigned 4.8. T# base is in 256-byte units, PITCH and
extents are stored minus one. R128 consumes no upper SGPRs; it is admitted only for 2D
with WIDTH already equal to the AddrLib-aligned implicit pitch.

**READ:** [AMD Sea Islands ISA, sections 8.2.2–8.2.6 and 13.7](https://docs.amd.com/v/u/en-US/sea-islands-instruction-set-architecture_0)
defines R128, T#/S#, address operand order and DMASK. The preexisting interpreter
already implements MIMG dispatch through `Images`, passing raw T#/S# values. It did
not need a new instruction implementation. The differential's CPU texture unit uses
that interface; `gcn` retains its dependency-free boundary.

Supported resource profile: non-array 2D, BASE_LEVEL zero, dimension-valid mip chain,
single sample; unpacked DFMT 1/2/3/4/5/10/11/12/14, NFMT 0–7 subject to component width
(8-bit float and 32-bit non-integer/non-float are refused). Existing 8d integer paths
perform exact format conversion, default missing channels and apply DST_SEL. Packed,
compressed and sRGB formats, reserved selectors, ATC/interlacing, arrays/3D/cube/MSAA,
nonzero BASE_LEVEL and hardware LOD counters are named admission errors.

`Resource` reuses `opgpu_surface::resolve::image` and Liverpool's 2 KiB table. Linear,
1D thin and 2D thin layouts are admitted, including display/thin/depth/rotated micro
order where the existing resolver supports it. Mip offsets, padding and 2D-to-1D
degrade come from that crate. Base swizzle, PRT, invalid/misaligned pitch and split
microtiles are named admission errors. The SPIR-V address plan evaluates a macro row
arithmetically and derives coordinate-bit XOR basis vectors from `Layout::offset`.
It adds no second tile table. Split microtiles have a nonlocal split-slice term and
are explicitly outside this decomposition.

**READ (reported PS4 measurements, not rerun):** Mesa's `orbis_tile_tables.h` documents
the measured 8-pipe Liverpool configuration, the implied 2 KiB row size, and independent
pitch/array-mode cross-checks; it states that these tables determine every texture mip's
address. `ps4-mesa-docs` at `577c4b7`, `cts.md`, reports 147/147 fragment binding/sampler
tests passing (43 descriptor-array cases), while geometry-stage sampling failed. It
also records a 3D slice-layout defect. These are useful PS4 facts; they do not measure
filter coefficient bits, arbitrary LOD approximation or this port's output. No console
experiment was run for 8e.

Supported S#: nearest XY/Z, NONE/POINT mip filtering, WRAP / CLAMP_LAST_TEXEL /
CLAMP_BORDER on X/Y, normalized or forced unnormalized coordinates, eight comparison
functions, and transparent-black/opaque-black/opaque-white border colors. Border is
formed before T# swizzle. Custom border tables, linear/aniso/mip-linear, mirror/half-
border modes, truncation/degamma/reduction, secondary bias and precision/rounding
switches are named admission errors, never treated as their nearest available mode.

## WQM and derivative precision boundary

The existing whole-wave `s_wqm_b64` expands each four-bit nibble exactly. The new path
handles per-lane masks by broadcasting each of the four members' mask bits and ORing
them, then writing a `Spread::Lane` result and `Spread::Any` SCC. SCC consumers needing
a wave reduction remain named errors. Expansion inside a parked per-lane region is
refused, preserving 8c R-a/R-b. WQM is never an identity operation.

`HostAbi::quad_broadcast` must guarantee GCN order `(x,y), (x+1,y), (x,y+1), (x+1,y+1)`,
including helper invocations and their initial registers. It must not implement a
workgroup barrier (a preceding lane fault can terminate an invocation). The runtime
must keep raster coverage/helper suppression at output, independently of guest EXEC.
The test ABI opts into native subgroup quad broadcasts; its consecutive-local-quad
mapping is an **ASSUMED launch premise until the ignored GPU tests run**. No wave64
subgroup size is requested. **READ:** the earlier MoltenVK measurements show subgroup
32 and that requesting 64 is not enforceable; vertex subgroups are unavailable.

Nearest sampling of a single level with matching min/mag filters is independent of
derivatives, and works under EXEC narrowing. A get_lod or implicit mip selection needs
a complete executing quad; partial quads report `Fault::ImageQuad`. Such derivative
operations inside per-lane control flow are compile errors. Quads are evaluated before
descriptor selection/fault branches; no implicit derivative is placed in a descriptor arm.

General AMD LOD approximation is not specified by the examined ISA or measured by the
sources. This implementation accepts affine axis-aligned gradients whose nonzero
maximum texel footprint is a normal power of two, obtains log2 from its exponent, then
applies bias and limits. Other footprints, zero gradients and non-axis quads report
`Fault::ImageLod`. This restriction also applies to get_lod on a one-level image, where
the raw result is observable. `_l` and `_lz` do not require quads. Point mip selection
uses clamped LOD and nearest-level rounding. Sampling coordinates/LOD reject nonfinite
and denormal inputs and magnitudes at or above 2^20 through `Fault::ImageCoordinate`;
texel-space coordinates are checked before any float-to-int cast. Invalid casts are
not emitted on unselected descriptor paths either.

These limitations can still refuse the compositor's filtered PS. There is no claim of
real compositor shader coverage, correct filtered pixels or a completed runtime draw.

## Validation and review

**MEASURED, CPU / SPIR-V only:**

- 19 opcodes × 2 T# widths validate with `spirv-val --target-env vulkan1.1` and execute
  through the interpreter's MIMG interface (38 synthetic cases, source/destination alias).
- 54 admitted DFMT/NFMT combinations produce valid modules. Format arithmetic is the
  existing 8d conversion path, not a newly guessed hardware conversion.
- 68 Mesa field-oracle records match, including address high bits, bias and limits.
- Address decomposition matches `Layout::offset` across admitted modes/sizes, three/five
  macrotiles per row, and high coordinate bits. Split-tile exception found by this test
  became a named admission error.
- A synthetic 341-dword PS with an SMRD-loaded T#, SGPR moves, WQM, get_lod, EXEC narrowing
  and 21 samples validates. Interpreter observes 64 query requests and 21 sample requests
  after narrowing to one lane. It contains no firmware instructions.
- Hand answers check nearest wrap/edge/three border values, runtime offset -1, and
  DMASK R/A packing. Separate tests check R128 consumes four resource SGPRs, per-lane
  WQM emission, narrowed sampling, derivative refusal and missing ABI/allocation errors.
- Focused suite: 2 library + 10 image + 7 existing error + 3 page-walk tests pass;
  3 new GPU tests are ignored. Clippy with `-D warnings`, formatting and rustdoc checks
  are run with the commands below.

The existing full buffer_rules target was also attempted: its 7 CPU checks passed and
16 GPU cases failed at device setup with `ERROR_INCOMPATIBLE_DRIVER`. This is no GPU
validation. New GPU tests are explicitly ignored; old tests were not relabeled.

The ignored image differential covers every implemented MIMG opcode on six tiling/
descriptor/mip/clamp/coverage combinations (114 runs), all final registers/DMASK/EXEC
against `gcn::interp` plus a scalar `Images` implementation using `Layout::offset`.
Separate ignored tests cover per-lane WQM and descriptor/mapping/quad/LOD/coordinate
fault guards. Their scalar texture oracle is R32_FLOAT; other formats reuse 8d's
already tested converters. They have **not** run here and remain a merge gate for the
supervisor, alongside independent code review.

Review findings during implementation:

| Finding | Resolution |
| --- | --- |
| Legacy emitter resolves a host binding from descriptor provenance, rather than the shader's descriptor value | Value-matched catalogue plus ordinary guest VA reads; no fallback binding |
| Legacy sampler delegates filter/border precision to the host and requires constant SAMPLE offsets | Software point sampling, explicit mode refusal, runtime signed offsets |
| WQM on an isolated lane mask cannot use scalar nibble expansion | ABI quad expansion, SCC spread retained, parked-region widening refused |
| Split depth microtiles break the compact address plan | Detected by CPU oracle; named admission error |
| A nonselected candidate can still execute coordinate arithmetic | Safe inactive operands and finite checks precede conversions |
| Existing library-test Launch omitted `initially_active` | Test initializer fixed to false so library tests build |
| Existing public mem rustdoc linked a private Flow field | Plain code reference so public `cargo doc -D warnings` succeeds |

## Reproduction

No Metal needed, from the repository root (the empty RUSTC_WRAPPER bypasses this
sandbox's unavailable sccache service):

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn-spirv/Cargo.toml --lib --test images --test errors --test page_walk
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/gcn-spirv/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo fmt --manifest-path graphics/gcn-spirv/Cargo.toml --check
RUSTC_WRAPPER= RUSTDOCFLAGS='-D warnings' cargo doc --offline --no-deps --manifest-path graphics/gcn-spirv/Cargo.toml
python3 graphics/gcn-spirv/oracle/image_fields.py ~/src/orbis-ports/mesa-ps4/src/amd/registers/gfx7.json > /tmp/image_fields.txt
diff -u graphics/gcn-spirv/tests/data/image_fields.txt /tmp/image_fields.txt
```

On a host with Vulkan/MoltenVK, `spirv-val` and working compute subgroup quads:

```sh
RUSTC_WRAPPER= cargo test --manifest-path graphics/gcn-spirv/Cargo.toml --test images -- --ignored --nocapture --test-threads=1
RUSTC_WRAPPER= cargo test --manifest-path graphics/gcn-spirv/Cargo.toml --test differential --test buffer_formats --test buffer_rules -- --test-threads=1
```

`OPGPU_VULKAN_LIB` selects the loader if needed. The image test's quad premise must be
verified by the WQM/LOD differential; a driver failure is not a pass or a skip.

## Git handoff

All changes remain in this worktree. The requested commit was attempted by staging the
explicit changed paths; `git add` failed before staging with:

```text
fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-8e/index.lock': Operation not permitted
```

The sandbox permits worktree files but not the shared Git metadata. No commit, push,
merge or beads operation was performed. After supervisor review/GPU validation, the
suggested task-branch commit message is `graphics: add admitted software MIMG sampling and image ABI (op-bmr.37)`.

## Proposed chapter 09 amendment (not applied)

> Port 8e samples 2D unpacked textures in software through the existing guest MAP
> mirror, matching actual SGPR T#/S# values against an admitted compilation catalogue.
> XY point/bilinear, point/linear mip filtering, runtime offsets, PCF, all eight clamp
> enums and fixed borders are implemented. General implicit/get_lod uses complete GCN
> quads, including helpers, with fine derivatives and deterministic eight-bit LOD.
> Precision details not fixed by GFX7 publications are labelled ASSUMED under the
> supervisor's filtering-deviation decision. Anisotropy, reduction, custom border
> tables and unsupported descriptor modes remain named refusals. The narrowing-only
> control-flow proof, MAP permissions and whole-draw fault handling remain in force.
> GPU validation of the extension and real compositor texture integration
> (`op-xe1.9`) are separate gates.

## Supervisor run and decision (2026-10-26)

**MEASURED (supervisor, Metal, M5 Pro / MoltenVK):** the three ignored GPU tests pass
(`every_mimg_instruction_matches_gcn_interp_on_gpu`, `image_faults_and_inactive_memory_guards_on_gpu`,
`per_lane_wqm_matches_the_wave_interpreter_on_gpu`).

**Decision (supervisor):** the strict nearest-only profile would keep refusing the compositor's
filtered shaders. Linear (bilinear/trilinear) filtering and general implicit LOD are implemented in
the software texture unit with the most specific published GCN/GFX7 rules available (sub-texel
weight precision, LOD computation from derivatives, rounding), labelled ASSUMED, in the same
accepted-deviation class as rasterisation precision (chapter 15): differences of at most one LSB per
channel are accepted until a console differential measurement exists. That measurement (sampling
test textures on the PS4 GPU and reading results back, e.g. through mesa-ps4) is a separate bead.

## Filtering extension following the supervisor decision

This extension starts at `2a72e9a`, on the same task branch. Bilinear/trilinear,
general finite quad LOD and get_lod replace the strict precision refusals. The original
19-opcode scope, descriptor-value catalogue, page walk and resource restrictions remain.
No runtime integration, console access or captured shader/descriptor bytes were added.

### Published rules and assumptions

The most specific sources examined are below. **READ** describes a statement in the
source, not a console measurement. Precision labelled **ASSUMED** is an explicit
software model under the supervisor decision, not a newly established GFX7 fact.

| Rule | Evidence and classification |
| --- | --- |
| Spatial/mip precision | **READ:** local mesa-ps4 `src/amd/vulkan/radv_physical_device.c:2056` reports `subTexelPrecisionBits = 8` and `mipmapPrecisionBits = 8`. This is a driver limit, not a bit-by-bit filtering algorithm or a PS4 measurement. |
| GFX7 precision flags | **READ:** `src/amd/common/ac_descriptors.c::ac_build_sampler_descriptor` programs `DISABLE_LSB_CEIL` for GFX6–8 and `FILTER_PREC_FIX = 1`; Mesa's `gfx7.json` locates them at S# word2 bits 29/30. |
| Point mip rounding | **READ:** [AMD Sea Islands ISA, table 8.12](https://docs.amd.com/v/u/en-US/sea-islands-instruction-set-architecture_0), `MIP_POINT_PRECLAMP`, adds 0.5 before clamping for point mip filtering; `DISABLE_LSB_CEIL` suppresses upward filter rounding. It does not specify all intermediate bits or tie rules. |
| Neighbor coordinates and filtering | **READ:** [Khronos Sampling](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/chapters/textures.adoc), Unnormalized to Integer Conversion / Texel Filtering: linear neighbors surround `u - 0.5`, and fractions weight neighboring texels; LOD selects adjacent levels for mip-linear filtering. The scale-factor operation uses texture-scaled derivatives and permits implementation-dependent footprint approximations. |
| GFX7 wrap mapping | **READ:** `src/gallium/drivers/radeonsi/si_state.c::si_tex_wrap` maps repeat/mirror, edge, border, half-border and mirror-once variants to all eight SQ_TEX enums. |
| Half-border and mirror formulas | **READ:** `src/gallium/auxiliary/gallivm/lp_bld_sample_soa.c`, nearest/linear coordinate wrapping, supplies the corresponding Gallium semantics: half-border clamps before the half-texel shift for linear filtering; point half-border clamps to the last texel. Mirror-once applies absolute value. These are API semantics mapped to GFX7, not measurements of its coordinate datapath. |

Local Mesa revision examined remains `fbae286fd75`. `sid.h` includes the generated
register header; `gfx7.json` is its source. The AMD ISA gives S# field layouts and
instruction suffix behavior, but no complete LOD logarithm/filter datapath. LLVM/ACO
image lowering passes sampler descriptors and coordinates to the texture unit; it
does not encode a more exact bilinear or implicit-LOD algorithm. No source examined
provides a PS4 filter-coefficient/LOD differential measurement.

The implemented numerical policy is explicit:

- **ASSUMED:** eight fractional bits for spatial and mip weights. With
  DISABLE_LSB_CEIL clear, fractions round upward to this grid; with it set, they round
  to nearest, ties even. Mapping the published ceiling control onto this grid, its
  tie rule, and applying it to mip fractions are assumptions. FILTER_PREC_FIX 0/1
  both use this grid; their unpublished internal difference is covered by the
  precision deviation, rather than pretending to know another datapath.
- **ASSUMED:** fine derivatives use each lane's row/column of its complete 2×2 quad.
  For texture-scaled vectors `dx = (du/dx,dv/dx)` and `dy = (du/dy,dv/dy)`, the
  isotropic squared footprint is `max(dot(dx,dx), dot(dy,dy))`. This supports skew,
  rotation, non-affine quads and non-power-of-two footprints. The API permits
  approximations; this norm and exact GFX7 derivative pairing are not fixed by the
  examined GFX7 sources.
- **ASSUMED:** implicit raw LOD is half the base-two logarithm of that footprint,
  rounded to 1/256. A zero footprint yields negative infinity, which clamps to the
  minimum level. Integer Q31 iterative squaring extracts the log fractional bits,
  so CPU and GPU never depend on different native `log2`/`sqrt` approximations.
  The eight steps and rounding are a software choice, not a claim about AMD's circuit.
- Primary sampler bias and `_b` apply to computed LOD, while `_l` supplies it and
  `_lz` forces level zero. S#/T# minima and S# maximum clamp the value to the view.
  Point mip filtering adds half before or after clamp according to
  MIP_POINT_PRECLAMP; linear mip filtering blends floor(LOD) and its successor,
  capped at the final level. **ASSUMED:** min/mag selection uses clamped LOD > 0
  for minification, otherwise magnification; boundary/tie details follow this model.
- **ASSUMED:** separable X then Y then mip lerps use non-contracted f32 RTE/FTZ
  multiply/multiply/add, with explicit endpoint selection, signed-zero and GCN NaN
  handling. This reuses the reviewed float primitives, independently of wave MODE.
  No intermediate re-quantization of normalized texel values is invented. Exact
  accumulation precision and hardware treatment of exceptional texels remain unmeasured.

These choices let the software model execute filtered shaders. The supervisor accepts
sampling precision in the raster-precision deviation class, targeting at most one
channel LSB difference pending a console differential. **No measured PS4 error bound
is claimed here**, particularly around mip-selection discontinuities. CPU/GPU tests
remain bit-exact against the chosen model; they do not use the one-LSB allowance.

### Implemented filtering and remaining admission errors

S# XY_MAG_FILTER and XY_MIN_FILTER independently admit POINT (0) and LINEAR (1).
MIP_FILTER admits NONE, POINT and LINEAR. Each level gathers up to four taps; PCF
compares each tap before spatial/mip interpolation. Each tap wraps/clamps separately,
and fixed border colors precede the T# swizzle. Zero-weight spatial taps and mip
levels do not access memory and cannot contribute NaNs. Formats with integer results
are still point-only and cannot be comparison sampled.

All eight X/Y CLAMP enums are implemented: WRAP, MIRROR, CLAMP_LAST_TEXEL,
MIRROR_ONCE_LAST_TEXEL, CLAMP_HALF_BORDER, MIRROR_ONCE_HALF_BORDER, CLAMP_BORDER and
MIRROR_ONCE_BORDER. Signed runtime offsets enter texel coordinates before wrapping;
mirror-once/half-border ordering follows the Gallium semantics above. Normalized and
forced unnormalized coordinates remain supported.

Named refusals remain for MAX_ANISO_RATIO nonzero or anisotropic XY filters (2/3),
reserved mip/Z filters, reduction FILTER_MODE, custom border tables, coordinate
truncation/degamma, secondary bias, nonzero PERF_MIP snapping, and other unimplemented
semantic/reserved fields. PERF_MIP is now refused because it can snap linear mip
fractions; it is not treated as a harmless cache hint. Z filtering/PERF_Z have no
volume effect on the admitted non-array 2D resources. Resource restrictions (including
packed/compressed/sRGB, base-level, arrays, split microtiles and PRT) are unchanged.

Finite coordinate bounds and denormal-input rejection remain. General zero/non-axis/
non-power-of-two gradients no longer raise ImageLod; that ABI bit is reserved for
compatibility. Partial executing quads raise ImageQuad, and derivatives under parked
per-lane control flow remain compile errors. A single-level sample with matching
min/mag filters needs no derivatives; differing min/mag filters now correctly require
LOD even on a single-level view. No parked lane or missing helper is invented.

### Interpreter and corpus evidence

`gcn::interp::texture` is the dependency-free scalar software texture unit, taking an
admitted `View` and converted texels through `Texels`. Its sampler validation is shared
with gcn-spirv; address/format backends retain their existing roles. Both sides implement
the same documented weight/log/lerp rules. The SPIR-V side uses integer log arithmetic
and the reviewed float lowering, so driver transcendental precision is irrelevant.

MIMG requests now carry the actual address VGPR snapshot for all four quad members and
the quad EXEC bits. The interpreter snapshots all address registers before *any* lane
writes its result, handling source/destination aliasing, earlier VALU coordinate writes,
repeated samples and loops. The test texture unit no longer guesses coordinates from
wave-start registers. `interp_api` includes an aliased-result quad regression.

**READ:** `t5-draws.md` inventories 67-dword textured and 341-dword filtered compositor
PS programs; the latter has 21 samples and get_lod. It identifies T# at s0 and S# at
s8 after scalar loads. It records **no S# word values or decoded filter/clamp enums**.
Its startup dependency capture contains the initial clear shaders, not the later
textured descriptors; later shader inventory records features rather than S# payloads.
**MEASURED here:** targeted searches of the private `inventory` and
`draw-inventory-final` graphics backend logs found no sampler-word/S# record. No kernel
or console data was examined. Therefore the compositor's actual sampler modes are
still unknown; none is inferred from the phrase “filtered rectangle.”

The extension covers all ordinary isotropic XY/mip combinations and all eight clamp
enums, including Mesa's GFX7 precision-flag combination. It cannot claim actual
compositor S# admission until `op-xe1.9` captures/resolves those values; anisotropy,
sRGB or an unsupported field can still produce a named refusal.

### Extension validation and commands

**MEASURED here (CPU/SPIR-V, no Metal):** the image target has 13 passing CPU tests,
four ignored GPU tests, and 84 new filtering cases that execute in the interpreter
and pass spirv-val. The original 38 opcode/width and 54 format modules still validate.
The new cases cover R32_FLOAT/RGBA8_UNORM, all clamp enums/fixed borders, upward/RTE
weights, min/mag differences, PCF, trilinear boundaries, point-mip preclamp ordering,
non-affine/non-power-of-two/zero gradients, actual VALU-written coordinates, sparse EXEC,
aliases, and zero-weight NaNs/unmapped mip levels. Hand answers establish bilinear
65.5, trilinear 5033.25 and PCF 0.5. Interpreter unit tests bound the integer log against
an independent f64 logarithm over 241 exponent classes and a mantissa sweep, and check
weight ties/endpoints/mirror wrapping. Existing interpreter API, memory and 275 known
answer cases pass. These are not new GPU or PS4 measurements.

Run CPU validation from the root:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn/Cargo.toml --lib --test interp_api --test interp_cases --test interp_memory
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn-spirv/Cargo.toml --lib --test images --test errors --test page_walk
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/gcn/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/gcn-spirv/Cargo.toml --all-targets -- -D warnings
```

The supervisor's earlier three-test Metal pass applies to the strict commit only.
The new ignored differential compares all final state bits against the interpreter
on the 84 filtering cases; the old GPU tests remain and the former ImageLod fault
case now expects successful general LOD. Run all four on Metal/MoltenVK:

```sh
RUSTC_WRAPPER= cargo test --manifest-path graphics/gcn-spirv/Cargo.toml --test images -- --ignored --nocapture --test-threads=1
```

Or only the new differential:

```sh
RUSTC_WRAPPER= cargo test --manifest-path graphics/gcn-spirv/Cargo.toml --test images filtered_modes_and_general_lod_match_gcn_interp_on_gpu -- --ignored --exact --nocapture --test-threads=1
```

New Metal execution, performance/register pressure and real compositor pixels are
unmeasured in this sandbox. The existing S21 pipeline compilation ladder remains
the runtime's responsibility; no native image-filter fallback or shader substitution
was added.

The full interpreter suite passes (57 tests; three existing external-corpus tests
ignored). The focused gcn-spirv CPU suite passes (25 tests; four GPU tests ignored).
Both crates pass clippy with warnings denied, formatting, and public rustdoc with
warnings denied. `git diff --check` passes.

### Extension Git handoff

Staging the explicit extension paths was attempted after validation. `git add` again
failed creating the shared worktree `index.lock` with `Operation not permitted` (the
same metadata path recorded in the initial handoff). The extension is therefore
uncommitted in this worktree; the supervisor's `65b6879` / `2a72e9a` commits are intact.
No push, merge or beads operation was attempted. Suggested commit message:
`graphics: extend software texture filtering and general quad LOD (op-bmr.37)`.

**MEASURED (supervisor, Metal, 2026-10-26):** after the filtering extension all four ignored GPU
tests pass, including `filtered_modes_and_general_lod_match_gcn_interp_on_gpu` (73 s run).

**Review fix (2026-10-26, P2 — mixed-catalogue derivatives):** quad broadcasts still
precede descriptor selection and fault branches, but the completeness fault now
requires a live match of a T#/S# pair that needs derivatives. Only those pairs receive
the quad snapshot, and implicit LOD validation/arithmetic runs behind their live
descriptor-match predicate. An unused differing-min/mag sampler or multi-level
resource can no longer force ImageQuad or gradient evaluation on a selected
single-level point sample. The CPU regression validates six selected-only/mixed/order
variants with synthetic 128×64 R32_FLOAT, texel (0,0)=1.0, EXEC=1, DMASK=1 and NaNs in
inactive helper coordinates; the interpreter returns 1.0 in each. The ignored GPU
differential compares all final state, and also selects the derivative sampler in both
catalogue orders to check partial-quad ImageQuad and successful complete-quad sampling.
**MEASURED here:** 26 focused CPU tests pass, five GPU tests are ignored; spirv-val,
clippy with warnings denied, formatting, public rustdoc with warnings denied and
`git diff --check` pass. GPU execution of this fix is unmeasured here. Run its GPU
regression from the repository root with
`RUSTC_WRAPPER= cargo test --manifest-path graphics/gcn-spirv/Cargo.toml --test images mixed_catalogue_derivatives_match_gcn_interp_on_gpu -- --ignored --exact --nocapture --test-threads=1`.
Staging these four changed paths failed with `Operation not permitted` creating the
shared worktree `index.lock` at the path recorded above; this review fix remains
uncommitted. No push, merge, beads or console operation was performed.
