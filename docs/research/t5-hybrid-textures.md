# T5 hybrid textures — op-xe1.13

## Native coordinate-fault counter expectation

2026-10-27. The supervisor's Metal run reports `native_sites=2` for the
unconditional native linear fault fixture. This is the expected cumulative
planning count. The initial deferred draw selects its one sample site, then
`finish_batch()` finds its coordinate fault and restores the good prefix.
`DrawEngine::flush()` replays the exceptional suffix synchronously through
`execute()`/`run()`, selecting the same site again. Native planning must refresh
descriptors and backing observations during recovery; its counter includes
cache hits. This fixture has no GET_LOD, and the S21 retry runs entirely within
the pipeline cache without calling native planning.

The GPU assertion now checks two native selections in Hybrid (zero in
Software), one queued draw and one recovery, two draw attempts, two translated
stages followed by two translation-cache hits, and one successful pipeline
creation followed by a pipeline-cache hit. Failed create records are accounted
for by the separate S21 spill-attempt counter. The fault, zero completed draws,
unchanged target and withheld label/completion assertions remain required.
The CPU snapshot-cache regression also verifies cumulative selections over
repeated planning calls, and the fixture audit proves one native site with no
software image/query site. Counter semantics are documented in the public
stats type; no product execution or cache policy changes.

Validation here: all 157 runtime CPU tests pass, including the counter and
one-site fixture audits. The strengthened GPU assertions compile; their
execution still requires the supervisor's Metal rerun.

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws hybrid_unconditional_native_linear_coordinates_fault_before_completion \
  -- --ignored --exact --test-threads=1 --nocapture
```

## Buffer divisor follow-up: bound helper parameters at the division

2026-10-27. **Regression on this branch:** the strict
`buffer_formats::every_divisor_is_at_least_one` test passes at `da312c3^`
and fails at `da312c3`, reproduced by building both archived revisions in a
temporary checkout. That commit extracted `buffer_offset_body` into a shared
helper. Its `INDEX_STRIDE` and `ELEMENT_SIZE` divisors became opaque function
parameters, losing the local positive-bound expression. Host-resolved spans,
record STRIDE, push constants and later folded loads are not the cause.
The earlier report below established failure at an earlier branch commit,
not on main; calling it pre-existing without that qualification was incorrect.

The fix emits `UMax(parameter, 1)` for both divisors inside
`buffer_offset_body`, before all four divide/modulo operations. It applies
even when a non-swizzled instruction discards the swizzled calculation.
The strict proof test is unchanged and now passes for both its fixed-dword
and runtime-format shaders. The separate exact-quotient helper already
clamps its divisor locally and requires no change.

**Semantics:** AMD's [buffer addressing and range rules, sections 8.1.5.1–3
and table 8.5](https://docs.amd.com/v/u/en-US/southern-islands-instruction-set-architecture)
specify INDEX_STRIDE values 8/16/32/64 and ELEMENT_SIZE values 2/4/8/16.
Thus both lower bounds are identities for every decoded descriptor. The
record STRIDE remains zero when requested: linear addressing is
`index * stride + offset`; at stride zero NUM_RECORDS is a byte count,
with out-of-range reads returning zero and writes discarded. The existing
CI interpretation and whole-access bounds policy are recorded in
[the 8d note](port-gcn-spirv-8d.md).
No bound is imposed on record STRIDE or NUM_RECORDS. The new CPU regression
executes the emitted offset instructions against both address equations,
including all INDEX_STRIDE/ELEMENT_SIZE encodings, representative record
strides including zero, wrapping offsets, and opaque zero divisor parameters
in the unused swizzled calculation.

**Validation:** 452 CPU tests pass with zero test failures: drawstate 46,
GCN 59, compiler 46, PM4 71, runtime 157, surface 11, tiling 23, transport 29,
and Vulkan 10. GPU-dependent compiler tests are explicitly excluded; the
other crate defaults retain their declared ignored tests. The tenth manifest,
the legacy `graphics/tools/replay` prototype, cannot load its missing
`graphics/third_party/unemups4/crates/core/Cargo.toml` dependency (exit 101).
It runs no tests. No dependency or prototype repair is included in this fix.

```sh
env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/gcn-spirv/Cargo.toml --test buffer_formats \
  every_divisor_is_at_least_one -- --exact --nocapture

env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/gcn-spirv/Cargo.toml --lib mem::tests
```

## Review 3: exact native filtering and the cached S21 retry

2026-10-27. **Supervisor decision:** keep native texel reads, but perform
linear interpolation with the software unit's exact GFX7 arithmetic. This
supersedes the hardware-linear/one-LSB profile described below. There is no
texel-value-range routing or finite-float range assumption.

[Native lowering](../../graphics/gcn-spirv/src/image/native.rs) now uses
`OpImageFetch` of the 1D/2D footprint. Every admitted component is uploaded as
its original bits in RGBA8/16/32_UINT, with the existing component expansion.
This also avoids driver UNORM/SNORM conversion rounding: the shared helper
calls the software unit's `image_to_reg`, `weight`, `map_texel` and `lerp`.
It quantizes each fraction to 1/256, chooses ceil or ties-even according to
`DISABLE_LSB_CEIL`, then blends X before Y in the same multiply/multiply/add
order with the same FTZ, signed-zero and endpoint rules. One helper per
structural format/sampler profile serves all matching instruction sites;
the 21-sample fixture contains four image fetches and 21 helper calls.

Texel coordinates are validated before wrapping. Repeat, mirror, clamp-edge
and clamp-border use the same software address mapper; border replacement
happens before interpolation, including absent components. Zero-weight taps
do not read an image. Fetch uses integer coordinates and explicit level zero,
so hardware sampler addressing and fractional precision do not participate.
Unsupported modes 3/4/5/7, mip chains, comparisons and the existing special
float cases retain their previous fallbacks. Integer images with linear mip
filtering are now refused even for a single-level image, matching software.
The CPU regression replays both TextureModes and checks the same
`skipped_shader_compile` and underlying integer-filter refusal.

Why hardware linear could not establish equality: Vulkan's
[linear coordinate rules](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/chapters/textures.adoc#textures-unnormalized-to-integer)
and [subTexelPrecisionBits requirements](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/chapters/limits.adoc#limits-subTexelPrecisionBits)
specify fractional precision, without imposing GFX7's upward rounding.
[MoltenVK 1.4.2](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKDevice.mm#L2907-L2911)
reports eight subtexel bits on Metal; that report does not prove the GFX7
rounding rule on Apple hardware. The raw UINT fetch path needs no gather or
floating-format filtering support. MoltenVK's
[format mappings and Metal capabilities](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKPixelFormats.mm)
provide the RGBA8/16/32_UINT read formats; device admission still queries the
actual sampled-image and transfer capabilities. Offline conversion of the
synthetic modules produces `texture2d<uint>.read`, with no hardware sample.

The signed-float regression uses -128/+128 and fraction 513/1024 in both
half and f32 textures. Ceil gives exactly 1.0 (BGRA8 255), ties-even gives
exactly 0.0, and unquantized interpolation would give .25 (BGRA8 64).
The GPU fixture also XORs the sampled RGB bits with the independently known
answer before integer conversion and export: even a one-bit error becomes a
visible 255 instead of zero. Existing native/software pixel comparisons now
require equality. A separate unconditional linear fixture exercises invalid
raw and texel-domain coordinates, demands native selection and
`ImageCoordinate`, and withholds both target publication and completion.

The [cached pipeline path](../../graphics/vulkan/src/pipeline.rs) again
retries `ERROR_INITIALIZATION_FAILED` using
[S21 register arrays](../../graphics/runtime/src/spill.rs), before recording
a draw. The alternate SPIR-V modules and pipeline have their own full keys;
an alias reuses the successful alternate without recompiling or spilling
again. Deterministic rejection of both variants is cached and reported as
`graphics pipeline spill failed: ...`; allocation/device errors keep their
original cause. `PipelineStats::spill_attempts` counts actual retries, and
compile timing includes both variants. A mocked Vulkan regression forces
the first creation to fail, verifies the alternate key and repeated lookup,
and covers double rejection and transient failure. Actual spilled native
and software fixture modules also pass `spirv-val` and offline MSL conversion.

**Validation here, CPU only:** 157 runtime, 10 Vulkan, 59 GCN, 71 PM4,
46 drawstate, 11 surface, 23 tiling, 29 transport and 44 compiler tests pass.
The broader compiler CPU run has one failure:
`buffer_formats::every_divisor_is_at_least_one`. The same divisor-proof
failure reproduces from committed HEAD in a separate temporary checkout;
the changed image code is not involved. GPU-dependent compiler tests were
explicitly excluded. All 135 exported synthetic SPIR-V modules convert to
MSL through the installed MoltenVK converter. Apple `metal` compilation
cannot start because Xcode reports a missing Metal Toolchain component.
GPU execution remains unmeasured here. Architecture/ADR updates and bead
closure remain the supervisor's work.

Exact GPU gates (the first includes the new bit and coordinate regressions):

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws hybrid_ -- --ignored --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_pipeline_cache_runtime_resources_reuse_structural_classes \
  -- --ignored --exact --test-threads=1 --nocapture
```

The forced compiler-failure regression requires no GPU:

```sh
env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/vulkan/Cargo.toml \
  pipeline::tests::compiler_refusal_retries_and_caches_spilled_pipeline_under_its_own_key -- --exact
```

## R21 follow-up: prove fault fixtures and distinguish warm compilation

2026-10-27. **Supervisor MEASURED:** bounded mirror passes 49/52 public GPU
tests and the private r9/r10/r11/setup replays on Metal. The first r10 run after
a shader change misses the two-second compiler gate; a subsequent run passes.
Public failures are recorded privately in `/private/tmp/r21-fail.txt`.

All three reported public failures have **incorrect synthetic fixture
preconditions**, independently reproduced on the CPU. Runtime sampler mapping,
fault reporting, MAP permissions and completion behavior are not changed to make
them pass. The pixel tolerance and fault/withheld-completion assertions remain.

1. **Border differential:** `hybrid_address_fixture` inherits the rectangle's
   `CB_BLEND0_CONTROL=0x65010504`, using source-alpha/inverse-source-alpha RGB
   blending into a target initialized to 17. Its CPU oracle returns the raw
   shader export. A transparent-black border exports RGBA zero, so the correct
   blended framebuffer retains 17, rather than the oracle's raw zero. This is
   why native and software match each other but fail the CPU comparison.
   The differential now explicitly disables blending, isolating sampling;
   existing blend tests continue to cover blending. Vulkan defines the blend
   as combining source and destination, not replacing the framebuffer with the
   raw shader export: [framebuffer blending](https://docs.vulkan.org/spec/latest/chapters/framebuffer.html#framebuffer-blending).

   Mode **6 is `SQ_TEX_CLAMP_BORDER`**, not mirror-once-half-border (5).
   The mapping to Vulkan `CLAMP_TO_BORDER` is correct. The repository's
   generated GFX7 oracle agrees with [Mesa's GFX7 enum source](https://raw.githubusercontent.com/chaotic-cx/mesa-mirror/main/src/amd/registers/gfx7.json).
   Modes 3/4/5/7 already route to software as `native_address_mode`; a new CPU
   regression proves all eight route choices, and the GPU differential now
   covers all eight modes, all three borders and both filters. Modes 0/1/2/6
   still require native sites; unsupported modes require the named fallback.
   No format, border replacement or address semantic was guessed or broadened.

2. **Coordinate fault:** at 65,536, the point fixture faults after converting
   normalized coordinates to the 64-wide texel domain. The filtered fixture
   first executes GET_LOD, whose coordinate is still within the admitted finite
   domain, then narrows EXEC before sampling. All its sample lanes are masked
   off at that input. The independent GCN interpreter returns success with
   **zero samples** for the filtered fixture, matching the reported GPU result.
   Faulting an inactive sample would violate EXEC semantics; see AMD's public
   [GCN ISA, section 3.3](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/gcn3-instruction-set-architecture.pdf).
   The corrected filtered fixture uses 1,048,576, the existing finite-domain
   boundary, so GET_LOD faults before any narrowing can hide the invalid access.
   Point sampling keeps the 65,536 texel-domain fault and also tests the raw
   1,048,576 boundary. A CPU regression checks the old input's different
   outcomes and the corrected input's exact image-domain error. Software and
   native modules both validate; GPU tests still demand `ImageCoordinate` and
   no label/completion.

3. **Buffer fault:** the old V# base `0x1_0000_7ff8` has eight bytes before the
   shader MAP ends, but the readable IB MAP starts immediately at
   `0x1_0000_8000`. All three vertex loads succeed in the independent interpreter.
   The first load's W is the IB's NUM_INSTANCES value 1, interpreted as a
   denormal float; the graphics ABI correctly refuses the unsupported projection
   as `skipped_PA_CL_NANINF_CNTL_nonfinite_position`, not `Memory`.
   The corrected base is `0x1_0002_3ff8`, the last eight readable bytes of the
   target allocation, followed by an unmapped gap. The CPU proves the eight-byte
   prefix remains readable, the full position load crosses the MAP boundary,
   and the interpreter reports `Memory` before exporting a position. This keeps
   both the resolved-prefix and forced-page-walk paths meaningful. The GPU
   assertions still require `Memory`, unchanged target bytes and no completion;
   V# resource OOB remains the separate zero-result case. Sources are the
   authored [fixture](../../graphics/runtime/tests/support/draw_fixture.rs),
   [MAP reader](../../graphics/runtime/src/memory.rs) and existing graphics
   position checks in [the ABI](../../graphics/runtime/src/shader.rs).

**Warm gate:** the r10 cache replay now has three explicitly logged passes:

- Pass 0, `cold-measurement`: report initial compiler cost without applying the
  warm gate. Create exactly one pipeline per distinct successful key.
- Pass 1, `warm-fresh-device`: drop the first DrawEngine/device and replay with
  fresh translation/module/pipeline caches. Create one pipeline per distinct key
  again and enforce `OPGPU_MAX_SUBMIT_COMPILE_US=2000000` unchanged. This measures
  actual pipeline creation with the driver/system cache warmed by pass 0.
- Pass 2, `application-cache`: retain pass 1's engine and require zero creations
  and a cache hit for every executed draw. This cannot substitute for pass 1's
  compile-time measurement.

Every pass retains no-fault, named no-output refusals, labels, stored completion
value, interrupt and batch/publication checks. The test does not claim a cold
compile within two seconds or enable MoltenVK persistent cache files. This
supersedes the older cold-gate commands/descriptions below; the command itself
and numeric budget are unchanged.

Validation here: **147 CPU tests passed** (50 library, five display, 59 draw,
33 execution), including the three new fixture proofs. No GPU or console run
was made. The corrected GPU cases and fresh-device warm gate remain **OPEN**
for the supervisor. No product shader/cache/mirror behavior is changed.

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws hybrid_native_address_offsets_and_borders_match_software_and_cpu \
  -- --ignored --exact --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws hybrid_native_coordinates_keep_software_fault_and_completion_boundary \
  -- --ignored --exact --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws resolved_buffer_range_faults_match_page_walk_and_oob_stays_zero \
  -- --ignored --exact --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-r22-warm-564.log 2>&1
```

## Follow-up: separate Metal API stages and simplify exact repairs

2026-10-27. **Supervisor MEASURED:** the committed feedback-table round still
takes **49.4 s** cold pipeline creation for r10 submit 564, against the earlier
**13.1 s** offline frontend total. The difference is a reason to measure the
driver boundaries, not proof of which compiler phase consumes it: source
conversion, library creation, lazy function retrieval, pipeline linking and
OS/compiler cache state all differ between those paths.

**Diagnostic implemented:** [standalone Metal timer](../../tests/tools/README.md).
The Objective-C CLI under `tests/tools/` is outside every product build. It
accepts paired vertex/fragment `.metal` files or separately linked `.metallib`
files; records each library creation and function retrieval; then records the
linked render-pipeline call. JSONL flushes a begin/end around each API call,
so earlier measurements survive a later stall or error. File reads/copies are
outside those intervals. Settings are reported with OS/device metadata. The
minimal descriptor matches our BGRA8Unorm, single-sample, vertex-pulling triangle
pipeline, with optional D16Unorm, the production blend choices and RGBA mask.
Required function constants are explicitly rejected. The source path exposes
math/language/invariance choices; metallib mode rejects those overrides because
they are baked in. It uses no binary archive, changes no product cache policy,
and creates no command queue or draw. Source/library/function calls may perform
lazy work; timings identify API boundaries, not undocumented Apple passes.

**Logging correction:** for per-operation MoltenVK timings use
`MVK_CONFIG_LOG_LEVEL=3`, `MVK_CONFIG_PERFORMANCE_TRACKING=1` and
`MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=1`. Style **2** in earlier
commands emits device-lifetime summaries. Style 1 reports each operation's
latest duration alongside cumulative statistics. `MVK_CONFIG_TRACE_VULKAN_CALLS=6`
brackets each pipeline creation with thread IDs/duration; associate its activity
events with the following opgpu pipeline ordinal/fingerprints. Read the latest
value, not the average or maximum. Events cover SPIR-V conversion, MTLLibrary
creation, function retrieval/specialization and linked pipeline creation. The
[configuration enums](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/Docs/MoltenVK_Configuration_Parameters.md)
and [activity logging implementation](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKDevice.mm#L4343)
agree with the installed headers. Exact build, source/metallib and r10 gate
commands are in the tool README, including offline `metal`/`metallib` steps and
private output paths. A separate `MVK_CONFIG_DEBUG=1` replay logs actual math
and invariance options; it also logs private shader contents, so keep it outside
git. The normal performance command does not enable shader-code logging.

### Exact simplifications retained

Module 04 still has hundreds of guarded buffer components, always-inlined
helpers and a coefficient VS that invokes the guest program for three corners.
There are no actual SPIR-V loops in this audit; the MSL preamble's unused matrix
templates are not evidence of an executable shader loop. No new register-file,
control-flow or precision policy is introduced. Two repeated expression classes
can be simplified with bit-exact identities:

- FTZ tests only the exponent. Both signed zeros already equal their sign bit,
  so testing the mantissa/nonzero bit too was redundant. Native add/mul cores
  already flush and repair the result sign; complete native binary/mad helpers
  now do NaN selection without another output flush. For a tiny add result,
  unequal magnitudes use the larger operand's sign; equal magnitudes use
  `sign(a & b)`, covering exact cancellation and both signed-zero inputs with
  fewer predicates. S21 NaN payload/default-NaN repairs and NoContraction remain;
  denormal-preserving modes keep their integer arithmetic.
- Flat buffer bounds stay in u32. Compute saturating `room = records - soffset`,
  then require `off <= room && len <= room - off`. The guard rejects wraparound
  exactly as the previous u64 sum did, including zero lengths and
  `soffset > records`. VA addition and mirror/page/feedback checks remain wide
  and unchanged. Module 04's textual `ulong(` conversions fall **48 → 40**;
  compiler inlining formerly replicated these descriptor-bound conversions at
  every component access.

These changes reduce frontend work modestly; they do **not** establish a
solution to the remaining runtime/backend latency. Both CPU regressions execute
the actual emitted instructions. FP uses an independent f64 arithmetic oracle
with the contract's f32 rounding/FTZ/NaN policy, while the evaluator deliberately
simulates S21's wrong host zero signs and canonical NaNs. It covers every
exponent/sign, payload boundaries, near-cancellation, random pairs, sub/reverse
sub, multiply and unfused mad. Buffer bounds use the previous wide-arithmetic
oracle for both indexed modes, overflow, empty ranges, zero lengths, saturation,
strided cases and random inputs. Fault-stop placement, physical loads, named
refusals and all guest publication/completion ordering remain unchanged.

### Measurements and validation

Final CPU audit: **72 draws / seven shader pairs / 13 modules**, unchanged.
SPIR-V total **1,347,348 → 1,317,716 bytes**; MSL total
**1,101,279 → 1,085,834 bytes**. Source lines **25,377 → 25,414**: simpler
expressions can add temporary declarations, so line count alone is not a cost
metric. All 13 final modules pass Vulkan 1.1 `spirv-val` and offline Metal.

The following are consecutive serial passes, after Rust compilation/tests
finished, using the same installed converter (`-mv 3.0`), default offline Metal
optimization and private SDK cache. These are not newLibrary/pipeline timings.
The first module includes variable compiler/SDK startup cost. Earlier passes
overlapping CPU builds were excluded from this comparison. Alternating module
04 alone measured baseline **4.56–4.65 s**, FP-only **4.44–4.45 s** after warmup;
one earlier FP-only pass was **5.55 s**. Do not claim a large timing gain from
these small changes or compare this warmed total directly to the old 13.1 s.

| Module | Before MSL bytes / lines | Before Metal s | Final MSL bytes / lines | Final Metal s |
|---|---:|---:|---:|---:|
| 00 VS | 6,353 / 171 | 0.732 | 6,066 / 173 | 0.773 |
| 01 PS | 67,501 / 1,745 | 0.366 | 65,484 / 1,750 | 0.362 |
| 02 VS | 147,965 / 3,770 | 0.842 | 147,434 / 3,770 | 0.774 |
| 03 PS | 1,798 / 88 | 0.024 | 1,798 / 88 | 0.044 |
| 04 VS | 223,217 / 5,221 | 4.510 | 222,517 / 5,221 | 4.496 |
| 05 PS | 187,965 / 3,955 | 0.720 | 183,366 / 3,961 | 0.667 |
| 06 VS | 16,350 / 417 | 0.090 | 15,817 / 421 | 0.082 |
| 07 PS | 86,279 / 1,510 | 0.315 | 83,925 / 1,516 | 0.302 |
| 08 VS | 74,011 / 2,208 | 0.602 | 73,514 / 2,209 | 0.651 |
| 09 PS | 29,461 / 802 | 0.088 | 28,848 / 804 | 0.082 |
| 10 VS | 74,245 / 2,214 | 0.657 | 73,749 / 2,215 | 0.659 |
| 11 PS | 148,281 / 2,356 | 0.486 | 146,069 / 2,364 | 0.418 |
| 12 PS | 37,853 / 920 | 0.266 | 37,247 / 922 | 0.263 |
| **Total** | **1,101,279 / 25,377** | **9.699** | **1,085,834 / 25,414** | **9.572** |

Final private modules/MSL: `/private/tmp/t5-metal-stages-final`; final AIR/reports:
`/private/tmp/t5-metal-stages-final-air`; numeric report:
`/private/tmp/t5-metal-stages-final.json`. Baseline remains
`/private/tmp/t5-feedback-final`, with this pass's AIR/report at
`/private/tmp/t5-metal-stages-baseline-quiet-air` and metadata
`/private/tmp/t5-metal-stages-baseline-quiet.json`. Intermediate FP-only exports
and timing repeats are `/private/tmp/t5-metal-stages-candidate`,
`/private/tmp/t5-metal-stages-quiet.json` and
`/private/tmp/t5-metal-stages-repeats.json`. All are outside git.

**Validated here:** the host timer builds with `-Wall -Wextra -Werror`, help and
nine source/metallib/invalid-option describe cases pass without contacting Metal,
and offline AIR links into separate VS/FS metallibs. Runtime CPU suite **137
passed**; selected compiler CPU suite **31 passed**, including both new emitted
arithmetic regressions. The S21-mode validation, shared buffer component,
straight-line fetch validation and private setup-layout CPU checks also pass.
**No Metal device/GPU was used this round**, per the owner's instruction. API
stage times, GPU correctness and the unchanged two-second submit gate remain
**OPEN** for the supervisor. No module/pipeline count or performance assertion
was relaxed. No console payload/run, architecture/ADR/kernel edit, commit or
bead closure was made. Beads remains unavailable because Dolt cannot open its
lock in this sandbox.

---

## Follow-up: remove the feedback scan from shader code

2026-10-27. **Supervisor MEASURED:** the committed scalar round regressed r10
submit 564 to **175.8 s** pipeline creation, **153 s** for the worst pipeline.
The worst VS alone took **78.8 s** offline (FS **0.97 s**); LICM consumed roughly
**58 s** inside the inliner. Source-size reduction in the previous section did
not predict native compile time. Private driver dumps remain
`/private/tmp/t5-scalar-msl`.

**Root fix implemented:** replace the shader's linear dirty-alias scan with a
host-built sparse feedback table. Straight-line single-block fetch calls also
omit their synthetic once-loop. All 13 r10 modules now have **zero OpLoopMerge**
instructions, versus 13 in total before (11 feedback scans and two fetch wrappers).
Real guest loops and conditional-return structurization remain supported unchanged.

**MEASURED here:** the supplied offline Metal compiler runs with its SDK module
cache redirected into `/private/tmp`. A matched conversion/compiler pass takes
**82.387 s → 13.111 s** for all 13 modules; the worst VS takes
**74.512 s → 6.098 s**. Its LICMPass row disappears; the remaining report has
ModuleInlinerWrapperPass **3.972 s**, GVN **1.424 s**, InstCombine **1.263 s** and
CVP **1.169 s**. Pass rows are inclusive and must not be added together.
The compiler's remaining work is flat optimization, not the removed range loop.

**Targets are not met.** In the final pass, VS 02 takes **1.142 s**, VS 04
**6.098 s**, and PS 05 **1.057 s**. Repeats put the worst VS at approximately
5.5–6.1 s. All modules compile successfully, but the explicit one-second offline
budget exits nonzero. The unchanged two-second runtime gate cannot execute here:
instance creation still returns `ERROR_INCOMPATIBLE_DRIVER`, even with the
installed MoltenVK ICD explicitly selected. New pipeline/submit wall times and
GPU correctness remain **OPEN**. No compile threshold, fault, completion or pixel
assertion was weakened; no -O0, relaxed math, array-register retry or draw skip
was introduced.

### Feedback table and publication

The host groups the dirty resident's existing MAP aliases by 16 KiB guest page.
A private 128 KiB L1 indexes VA[39:26]; sparse 32 KiB L2 tables index VA[25:14].
An L2 entry is zero for clean, 1 when every aligned word overlaps dirty bytes,
or a device pointer to a 512-byte bitmap. Each bit denotes one aligned four-byte
read, and is set if **any** byte intersects any dirty interval. Unsorted,
overlapping and partial-page aliases therefore preserve exactly the old
`va < hi && va+4 > lo` test for HostAbi's aligned words. A zero root means no
feedback table. Safe root-table fallbacks keep speculative metadata loads valid;
non-40-bit VAs cannot report an alias hit.

The table is uploaded after stage runtime parameters, outside the admitted guest
mirror. Push 48..55 now carries its root; 56..59 is reserved, not a range count.
The 96-byte push layout and kernel/transport protocol do not grow. Each draw
snapshots/relocates its table through the existing ordered heap upload path;
pending uploads and native owners survive the batch fence. There is no fixed
256-alias storage limit or alias-count-driven flush. Exceptional metadata sizes
use the existing heap growth/retirement boundary, never a guest packet fault.
The ordinary MAP walk, partial-byte coverage and named ResidentFeedback
publish/retry still apply. Resolved buffer spans remain clipped around the same
aliases so they cannot bypass feedback. Texture alias discovery/invalidation,
render writeback, labels, interrupts and EOP boundaries are unchanged.

### Other compiler constructs and rejected experiments

`flow.rs` had three loop emitters: real GCN loops; a once-loop for their special
continue block; and a once-loop for subroutine returns from nested selections.
Only the last is redundant for a single-block fetch subroutine. That case now
emits its body and the same runtime BadReturn check directly; call-target and
post-call wave-fault checks remain. Conditional/early returns and real loop
continues retain their structured wrapper. No generic removal of merge blocks
or fault selections was attempted.

A nine-step branch-free binary search removed LICM but still took **8.263 s**
for VS 04; it was replaced by the fixed-depth page lookup. Block-local register
SSA caching gave **5.556 s**, and a conservative dominance-based experiment
**5.352 s**, without a material gain over the page-table candidate. Moving
register initialization into the guest-program function increased the measurement
to **7.657 s**. Those register/initialization experiments are reverted; their
extra compiler machinery is not in the diff. Register scalars, float semantics
and the current entry/exit arrangement remain as committed. SPIRV-Cross still
forces always_inline; no supported noninline output option was established and
no vendor/pin/patch file was edited.

### Every r10 module, before and after

Both columns use the installed MoltenVKShaderConverter **-mv 3.0**, the same
Metal toolchain, default optimization, **-ftime-report**, and the same warmed
private SDK module cache. AIR/report output directories are fresh. Times are
wall time for each standalone compiler process; no parallel module compilation
is used. These are single-pass measurements, not per-module Vulkan timings or
an assertion about runtime throughput. Ordinals match the previous CPU audit;
all 13 baseline SPIR-V fingerprints were matched to the supervisor's actual
scalar driver dumps before comparing. Every before/after module validates with
`spirv-val --target-env vulkan1.1`.

| Module | Before bytes / lines | Before Metal s | After bytes / lines | After Metal s |
|---|---:|---:|---:|---:|
| 00 VS | 6,353 / 171 | 0.889 | 6,353 / 171 | 0.829 |
| 01 PS | 68,030 / 1,753 | 0.507 | 67,501 / 1,745 | 0.454 |
| 02 VS | 150,073 / 3,778 | 2.063 | 147,965 / 3,770 | 1.142 |
| 03 PS | 1,798 / 88 | 0.039 | 1,798 / 88 | 0.040 |
| 04 VS | 226,198 / 5,229 | 74.512 | 223,217 / 5,221 | 6.098 |
| 05 PS | 189,239 / 3,963 | 0.996 | 187,965 / 3,955 | 1.057 |
| 06 VS | 16,506 / 425 | 0.077 | 16,350 / 417 | 0.076 |
| 07 PS | 86,555 / 1,518 | 0.447 | 86,279 / 1,510 | 0.453 |
| 08 VS | 79,630 / 2,220 | 0.884 | 74,011 / 2,208 | 0.938 |
| 09 PS | 29,686 / 810 | 0.130 | 29,461 / 802 | 0.132 |
| 10 VS | 79,869 / 2,226 | 0.889 | 74,245 / 2,214 | 0.883 |
| 11 PS | 148,541 / 2,364 | 0.610 | 148,281 / 2,356 | 0.663 |
| 12 PS | 38,081 / 928 | 0.344 | 37,853 / 920 | 0.345 |
| **Total** | **1,120,559 / 25,473** | **82.387** | **1,101,279 / 25,377** | **13.111** |

Private candidate SPIR-V/MSL: `/private/tmp/t5-feedback-final`. Matched baseline:
`/private/tmp/t5-scalar-fault-exits`. Compiler reports/AIR are in
`/private/tmp/t5-feedback-metal-before-matched` and
`/private/tmp/t5-feedback-metal-final-clean`; corresponding numeric reports are
those names plus `.json`. A separate compile of every actual supervisor MSL dump
also succeeded (`/private/tmp/t5-feedback-before-compiled`, **75.362 s** total,
**68.139 s** worst VS); it is not mixed into the matched table above.

### Validation and exact commands

Runtime CPU suite: **137 passed**. Compiler CPU checks: **32 passed** (29 in
the selected suite, plus single-block fetch/BadReturn, S21 float-mode and shared
buffer-component validation). Private setup-layout module validation also passes.
All compiler GPU targets build. The CPU feedback regression executes
the actual emitted SPIR-V integer lookup and compares it with the interval
oracle: all 4096 words of a mixed page, unsorted/overlapping aliases, full pages,
64 MiB and 40-bit edges, unmapped metadata branches, empty/cleared tables and
relocation to a new device base. The authored 300-partial-alias fixture validates
all native/array diagnostic modules. Its new ignored GPU test requires exactly
one feedback retry, correct pixels, no skips, and ordered label/interrupt delivery.
Existing GPU assertions remain intact. GPU execution remains OPEN as above.

Re-export and measure (choose fresh output directories):

```sh
env RUSTC_WRAPPER= OPGPU_KEY_AUDIT_NATIVE=1 \
OPGPU_KEY_AUDIT_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_KEY_AUDIT_OUTPUT_DIR=/private/tmp/t5-feedback-rerun \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_translation_specialization_histogram_without_gpu \
  -- --ignored --exact --nocapture

M=/private/var/run/com.apple.security.cryptexd/mnt/com.apple.MobileAsset.MetalToolchain-v27.1.266.1.tsAkYX/Metal.xctoolchain/usr/bin/metal
python3 tests/orbis/opgpu_pipeline_profile.py --audit-dir /private/tmp/t5-feedback-rerun \
  --converter /opt/homebrew/opt/molten-vk/bin/MoltenVKShaderConverter \
  --metal-compiler "$M" --metal-output-dir /private/tmp/t5-feedback-rerun-air \
  --metal-module-cache /private/tmp/t5-feedback-metal-modules \
  --max-metal-compile-seconds 1 > /private/tmp/t5-feedback-rerun.json
```

The last command reports every module then fails if compilation or the budget
fails. It emits only metadata on stdout; all source, AIR and detailed reports
stay private. SDK cache warmup is separate from guest module optimization.
For a single file, the successful sandbox command is:

```sh
"$M" -c /private/tmp/t5-feedback-final/module-04.metal \
  -o /private/tmp/t5-feedback-vs.air -ftime-report \
  -fmodules-cache-path=/private/tmp/t5-feedback-metal-modules
```

Run all public runtime GPU tests, including partial-alias feedback:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture

mkdir -p /private/tmp/t5-feedback-native-msl
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
MVK_CONFIG_SHADER_DUMP_DIR=/private/tmp/t5-feedback-native-msl \
MVK_CONFIG_PERFORMANCE_TRACKING=1 MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=2 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-feedback-native-564.log 2>&1
python3 tests/orbis/opgpu_pipeline_profile.py \
  /private/tmp/t5-feedback-native-564.log /private/tmp/t5-feedback-native-msl \
  > /private/tmp/t5-feedback-native-564-profile.json

RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test calls --test buffer_rules --test buffer_formats --test differential --test float_cases \
  -- --test-threads=1 --nocapture
```

Retain failed latency gates; do not infer a pass from faster offline compilation.
The existing r9/r11/setup layout/text and image GPU commands below also remain
required. No console/S24 run or commit was made; no architecture/ADR/kernel,
transport, pin/patch or Sony-data file was changed. Beads remains unavailable
because Dolt cannot open its lock; the existing issue was not closed.

---

## Follow-up: scalar registers, common exits and complete operations

2026-10-27. **Supervisor MEASURED**, committed resolved-buffer round: eight
pipelines, **40,447,238 us** creation time, **28,646,688 us** maximum, 13 modules,
**2,372,318 actual driver MSL bytes / 43,067 lines**. Evidence remains private:
`/private/tmp/t5-resolved-native-564.log` and `/private/tmp/t5-resolved-native-msl`.
These are the previous round's timings, not timings of this candidate.

**Candidate:** the four requested steps are implemented in order. The final
native CPU audit retains **72 draws / seven shader pairs / 13 modules**. It emits
**1,342,984 SPIR-V bytes**, **1,120,559 offline MSL bytes / 25,473 lines**. Against
the matching offline baseline, MSL bytes fall **52.2%**, lines **40.8%**. The
516-dword VS falls from **668,033 bytes / 12,861 lines** to **226,198 / 5,229**
(**66.1% fewer bytes / 59.3% fewer lines**). No private shader contents are in git.

**OPEN native measurement:** the r10 gate attempt in
`/private/tmp/t5-scalar-native-gate-attempt.log` fails at instance creation with
`ERROR_INCOMPATIBLE_DRIVER`. New pipeline creations, Metal compile times (including
per-module timings) and submit wall time cannot be measured here. The two-second
gate is unchanged. Offline MSL is a size proxy; conversion does not compile Metal.
The Metal Toolchain component is unavailable, as reported by the supervisor.

### Changes and semantic boundaries

1. Removed the MoltenVK production array preference and array retry, together
   with their unused cache/counters. Static VGPRs/SGPRs were already independent
   Private scalar variables in the translator; SPIRV-Cross now preserves them as
   individual thread locals passed individually where needed. No whole register
   file is passed to a helper. Relative register operations retain the existing
   explicit selection lowering. The old array transformer remains an explicit
   diagnostic in tests/the audit for reproducible baseline comparisons only;
   DrawEngine never invokes it.
2. Removed publication from every potential fault site. All guest normal and
   fault returns converge on the host entry wrapper. VS publication follows all
   three coefficient-corner executions; PS publication precedes the return/kill
   selection, so no-export fragments still report faults. One conditional atomic
   publishes the accumulated nonzero mask once per host invocation. Wave checks
   combine the shared atomic mark with the local fatal mask: a later corner
   cannot wait indefinitely before this invocation publishes. No barriers or
   completion signals were added.
3. MODE 192 flushes f32 input/output denormals, so its arithmetic core already
   uses native FAdd/FMul with NoContraction. Dropping all repairs would be wrong:
   [S21](s21-metal-float.md) measured Metal's canonical NaNs and `0 * -1 = +0`,
   unlike the GCN contract. Complete add/sub/subrev/mul and nonfused mad/mac now
   share input/output flushing and NaN processing inside argument-taking helpers.
   The mad core avoids re-flushing an already-flushed native product. Kept-denormal
   modes still use the guarded exact integer path. No NaN/zero/fusion deviation
   was introduced, and the runtime still uses NanMode::Gcn.
4. Statically 32-bit MUBUF/MTBUF component reads now share the complete operation:
   V# decode, descriptor bounds, modulo-2^32 swizzle/linear offset, alignment,
   resolved address/exact walk, witness and guarded load. An unmapped access
   returns a fault indicator; the caller stops before consuming it. Resource
   TYPE, live/unbound and format admission retain their checks. Narrow/dynamic
   formats retain their exact conversion and two-word all-or-nothing paths;
   SMRD retains its old-value/OOB policy. In particular this does not replace
   out-of-resource zeros with memory faults or admit unmapped in-resource bytes.

A final refinement records fatal bits only inside the actual stopping branch,
using a direct local OR. This removes the `graphics_record_fault` calls and
avoids mutating the accumulator on each successful potential access. Refusal
bits still accumulate conditionally. The private table, push constants, transport,
texture invalidation, feedback publication, batch boundaries, rollback and
writeback-before-label/interrupt contract are unchanged.

Installed SPIRV-Cross still emits `always_inline` despite DontInline; no vendor
file was changed. Sharing complete operations reduces the caller expression
size even with that driver constraint. Source size alone does not establish
Metal optimization cost. Per-module native timing remains unavailable: Vulkan
creation timings measure a VS/PS pair, not an isolated module. The profiler keeps
those pair associations without attributing a pair's time to either stage.

### Ordered size audit

Every cell is **MSL bytes / lines**. Ordinals identify the same first-occurrence
module in the healthy r10 capture, not shader content or hashes. All modules at
every step pass `spirv-val --target-env vulkan1.1` and the installed
`MoltenVKShaderConverter -mv 3.0`. The offline baseline differs slightly from the
actual driver dumps; comparisons below consistently use the same converter.

| Module (stage) | Baseline | 1: scalars | 2: publication | 3: complete FP | 4: component loads | Final fault paths |
|---|---:|---:|---:|---:|---:|---:|
| 00 (VS) | 8,310 / 217 | 7,104 / 180 | 7,042 / 178 | 6,221 / 173 | 6,221 / 173 | 6,353 / 171 |
| 01 (PS) | 106,678 / 2,102 | 98,055 / 1,962 | 95,564 / 1,919 | 72,813 / 1,871 | 71,368 / 1,803 | 68,030 / 1,753 |
| 02 (VS) | 442,656 / 9,394 | 378,191 / 8,547 | 365,065 / 8,319 | 260,845 / 8,034 | 164,696 / 4,013 | 150,073 / 3,778 |
| 03 (PS) | 2,853 / 127 | 1,930 / 90 | 1,845 / 88 | 1,845 / 88 | 1,845 / 88 | 1,798 / 88 |
| 04 (VS) | 668,033 / 12,861 | 584,829 / 11,743 | 566,990 / 11,437 | 375,018 / 10,906 | 245,561 / 5,542 | 226,198 / 5,229 |
| 05 (PS) | 349,544 / 5,632 | 304,651 / 5,144 | 295,611 / 4,997 | 214,165 / 4,783 | 199,044 / 4,117 | 189,239 / 3,963 |
| 06 (VS) | 18,154 / 473 | 17,377 / 442 | 17,012 / 436 | 16,953 / 438 | 16,953 / 438 | 16,506 / 425 |
| 07 (PS) | 137,714 / 1,897 | 123,529 / 1,729 | 119,486 / 1,658 | 90,693 / 1,596 | 90,693 / 1,596 | 86,555 / 1,518 |
| 08 (VS) | 102,013 / 2,472 | 97,777 / 2,381 | 93,642 / 2,315 | 83,707 / 2,292 | 83,707 / 2,292 | 79,630 / 2,220 |
| 09 (PS) | 46,779 / 967 | 42,538 / 890 | 41,276 / 868 | 31,150 / 839 | 31,150 / 839 | 29,686 / 810 |
| 10 (VS) | 102,252 / 2,478 | 98,016 / 2,387 | 93,885 / 2,321 | 83,950 / 2,298 | 83,950 / 2,298 | 79,869 / 2,226 |
| 11 (PS) | 302,503 / 3,305 | 256,282 / 2,868 | 247,303 / 2,725 | 156,923 / 2,514 | 156,923 / 2,514 | 148,541 / 2,364 |
| 12 (PS) | 56,213 / 1,098 | 52,172 / 1,027 | 50,405 / 996 | 39,989 / 966 | 39,989 / 966 | 38,081 / 928 |
| **Total** | 2,343,702 / 43,023 | 2,062,451 / 39,390 | 1,995,126 / 38,257 | 1,434,272 / 36,798 | 1,192,100 / 26,679 | 1,120,559 / 25,473 |

Steps 0–4 live outside git at `/private/tmp/t5-scalar-step0` through
`/private/tmp/t5-scalar-step4`; the final complete-exit/fault-branch audit is
`/private/tmp/t5-scalar-fault-exits`. Final metadata is
`/private/tmp/t5-scalar-final-audit.json`. The largest VS has zero register-file
arrays, zero `fp_mul_native`/`fp_add_native` calls, zero separate offset/range
helper calls and zero `graphics_record_fault` calls. There is one publication
call plus its definition, and one atomic-OR source site, in each module.

The profile utility now reports MSL line counts alongside bytes, buffer-component
helper calls, integer-array sizes and actual inline qualifiers. To reproduce the
final CPU audit, choose a fresh output directory:

```sh
env RUSTC_WRAPPER= OPGPU_KEY_AUDIT_NATIVE=1 \
OPGPU_KEY_AUDIT_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_KEY_AUDIT_OUTPUT_DIR=/private/tmp/t5-scalar-rerun \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_translation_specialization_histogram_without_gpu \
  -- --ignored --exact --nocapture
python3 tests/orbis/opgpu_pipeline_profile.py --audit-dir /private/tmp/t5-scalar-rerun \
  --converter /opt/homebrew/opt/molten-vk/bin/MoltenVKShaderConverter \
  > /private/tmp/t5-scalar-rerun-sizes.json
```

Do not set `OPGPU_KEY_AUDIT_ARRAYS` for the production candidate. Audit conversion
refuses an output directory inside a git worktree. Reports contain metadata only.

### Validation and native reruns

Runtime CPU tests: **135 passed**, including scalar-state/publication checks for
both plain and coefficient-wrapped shaders. Compiler CPU gates: **29 passed**,
plus the two new tests validating all S21 float cases/modes and repeated shared
buffer components. Every compiler GPU target builds (`--tests --no-run`). The
r9 CPU terminal-NOP replay, private setup-layout module validation and r10 native
module audit pass. The GPU tests retain
all pixel, fault, label, interrupt, feedback and cache assertions; none was
weakened. Native correctness and timing are OPEN for the reason above.

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture

mkdir -p /private/tmp/t5-scalar-native-msl
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
MVK_CONFIG_SHADER_DUMP_DIR=/private/tmp/t5-scalar-native-msl \
MVK_CONFIG_PERFORMANCE_TRACKING=1 MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=2 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-scalar-native-564.log 2>&1
python3 tests/orbis/opgpu_pipeline_profile.py \
  /private/tmp/t5-scalar-native-564.log /private/tmp/t5-scalar-native-msl \
  > /private/tmp/t5-scalar-native-564-profile.json

RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test buffer_rules --test buffer_formats --test calls --test differential --test float_cases \
  -- --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test images -- --ignored --test-threads=1 --nocapture
```

Run the r9/r11/setup layout/text GPU commands recorded below as well. Keep the
2 s gate failure if it misses; a separate run with only the compile-budget
variable unset may collect warm-cache data. No S24/console run, commit, bead
closure or architecture/ADR/kernel change was made. `bd prime`/`bd show` remain
blocked by the Dolt lock; work follows the owner's supplied instructions.

---

## Follow-up: resolved buffer spans, local faults and native 1D

2026-10-27, after the hybrid round was committed. **Supervisor MEASURED:** the
cold r10 replay still creates eight pipelines, takes **53,151,083 us** in pipeline
creation (**36,287,620 us** maximum), and **55,556,555 us** in the captured submit
replay. There are 13 modules / **3,243,225 actual driver MSL bytes**. The private
log and dumps remain `/private/tmp/t5-hybrid-native-564.log` and
`/private/tmp/t5-hybrid-native-msl`. This supersedes the previous round's OPEN
measurements below; it does not establish the two-second target.

**Candidate status:** host range resolution, local fault masks, typed-load pruning,
shared helpers and native single-row 1D are implemented. CPU validation passes;
new GPU correctness and native latency remain **OPEN**. An actual attempt with
`OPGPU_MAX_SUBMIT_COMPILE_US=2000000` fails at Vulkan instance creation with
`ERROR_INCOMPATIBLE_DRIVER` (`/private/tmp/t5-resolved-native-564.log`). No new
pipeline count, native compile time or submit wall time can be claimed here.
Nothing was committed, no bead closed, no console run and no kernel/architecture,
ADR, pins, build-patch or Sony-data edit was made. Beads still cannot open Dolt's
lock; work follows the owner's supplied op-xe1.13 decision and this follow-up.

### Buffer access and fault changes

The host constructs a fixed **104 × 24-byte table per stage**, appended to the
existing private runtime record; push layout and transport stay unchanged. Each
base-SGPR slot holds guest start, an exclusive four-byte access limit and a mirror
offset. The CPU follows admitted fetch calls and simple scalar values/loads to
find useful V# and SMRD bases. Liverpool V# high-word padding is masked exactly
as in the GPU decoder. Unknown inputs, loops, relative SGPR addressing, unsupported
scalar constructions and exhausted analysis limits simply retain the page walk.
The analysis is a best-effort acceleration hint, never guest admission or a draw
refusal. In r10's CPU audit, the large 516-/693-dword VSs each have two known base
slots; the fetch-calling 37-dword VS has five. The target is captured before a
call overwrites its return pair, including target/return aliasing.

Mirror layout construction caches contiguous **readable** guest/mirror spans;
per-draw lookup uses binary search rather than copying/rebuilding the mirror.
Dirty resident-target alias intervals split a span around the chosen base.
A base inside an alias remains unresolved. The host snapshots the table with
other ordered draw uploads, independently of pipeline reuse. The shader loads
three words per used slot once before guest execution/fetch calls; each mapped
word then uses `delta = actual_va - guest_start`, one `delta < limit` compare,
and the mirror word load. Underflow, overflow into the non-40-bit domain, holes,
permissions, subpage coverage and accesses leaving that span cannot be granted
by the hint. Misses use the **same** shared exact 40-bit coverage/feedback walk.

The original descriptor kind/format, stride/swizzle, resource bounds, EXEC,
alignment and byte witnesses remain. In particular V# OOB still returns zero;
an in-resource word lacking readable mapping still reports `Memory`. SOFFSET
and dynamic descriptor changes do not get clamped to the host hint: if their
actual address misses its span, the exact walk decides. A descriptor spanning
multiple readable regions can therefore use its fast subset safely. Buffer
descriptors/addresses/table values remain runtime data and never enter keys.

The generic 8/16/32-bit subword implementation was also being emitted for known
32-bit instructions. Static 32-bit loads now use one aligned word with the same
memory check/witness; their conversion is the identity, so they never call the
generic format converter. Narrow static formats share the existing exact
format-specific converter; genuinely dynamic formats keep `buffer_to_reg`.
Offset/swizzle and resource-bound calculations are shared argument-taking helpers,
not repeated expression trees. Statically impossible format-fault branches are
omitted; dynamic format faults remain.

Fault and refusal flags accumulate in initialized invocation-private masks.
Ordinary successful accesses perform **no atomic write**. A real fault publishes
pending bits before returning, preserving eventual visibility to wave loop/call
checks. The epilogue publishes outstanding refusal bits and does not publish a
mask already written by that invocation. Wave checks remain device-scope atomic
reads, rather than atomic-OR-of-zero. Helpers do not use a barrier. This preserves
fault/refusal names, prefix rollback, feedback publication and completion ordering.
Each generated module now contains **one atomic-OR publication site**, versus
**680** in the supplied largest VS. This is a source-site count, not a claim that
a whole draw has only one reporting invocation.

`BufferStats` reports catalogued/resolved/unresolved slot hints and host planning
time alongside `phase=textures`; the 564 replay prints it too. Counts include
attempts/retries and do not pretend to count GPU fast-path hits. The diagnostic
`DrawEngine::page_walk_buffers = true` zeros the table for exact differentials;
it changes runtime data only and adds no pipeline variant.

### Why 81 texture sites remained software

The real Metal summary gives the exact histogram: **78 `native_image_type`**
(ordinary 1D samples) and **3 `native_load_query_compare`** (queries). Those are
backend choices, not skipped draws. The candidate represents admitted level-zero
1D as a native 2D image with height one: point Y=0, linear Y=0.5, host Y addressing
clamped to edge. Only guest X and its offset/address mode are consumed. Pixel
upload/detile, swizzle, typed defaults, cache generation and publication checks
are otherwise unchanged. Authored half-float point/21-sample linear fixtures
have CPU module validation and an ignored native/software/CPU pixel gate.

CPU selection of all r10 samples now predicts **231 native / 3 software query
sites**, subject to actual device format capabilities; native Metal has not
verified that prediction. The six-file r12 CPU audit has 15 modules versus its
previous 14: four draws retain a named `native_float_special` fallback for one
1D texture. NaNs/infinities/subnormals are deliberately not pushed into a native
path whose exact conversion behavior has not been established. Queries remain
software because they produce GFX raw/clamped LOD results rather than texels.

### Per-module measurements and the forced-inline constraint

The following table joins prior native creation records to the same first-seen
shader ordering in the new private CPU audit. Pipeline creation times belong to
a **VS/PS pair**, not to an isolated stage. Candidate conversion times include
one converter process and file I/O per module; they are **not Metal compile time**.

| Audit module | Stage | Prior native MSL bytes | Candidate offline SPIR-V bytes | Candidate offline MSL bytes | Offline conversion us | Prior pipeline / pair creation us |
|---:|---|---:|---:|---:|---:|---|
| 00 | VS | 7,750 | 9,428 | 8,310 | 18,839 | 1 / 916,101 |
| 01 | PS | 140,393 | 142,800 | 106,678 | 22,883 | 1 / 916,101 |
| 02 | VS | 721,286 | 605,460 | 442,656 | 70,050 | 2 / 4,347,385 |
| 03 | PS | 2,262 | 2,964 | 2,853 | 12,108 | 2 / 4,347,385 |
| 04 | VS | 1,041,301 | 905,628 | 668,033 | 98,652 | 3 / 36,287,620; 4 / 8,954 |
| 05 | PS | 544,616 | 461,316 | 349,544 | 47,796 | 3 / 36,287,620; 4 / 8,954 |
| 06 | VS | 16,291 | 23,368 | 18,154 | 13,225 | 5 / 804,251 |
| 07 | PS | 144,215 | 202,912 | 137,714 | 27,907 | 5 / 804,251 |
| 08 | VS | 103,043 | 112,196 | 102,013 | 23,015 | 6 / 4,429,034 |
| 09 | PS | 48,023 | 60,100 | 46,779 | 15,989 | 6 / 4,429,034 |
| 10 | VS | 103,202 | 112,424 | 102,252 | 22,653 | 7 / 6,021,733; 8 / 336,005 |
| 11 | PS | 312,769 | 426,640 | 302,503 | 42,729 | 7 / 6,021,733 |
| 12 | PS | 58,074 | 76,196 | 56,213 | 17,950 | 8 / 336,005 |

All 13 candidate modules validate and convert. Totals are **3,141,432 SPIR-V** and
**2,343,702 offline MSL bytes**, with **433,796 us** sequential conversion. The
comparable prior offline MSL total was **3,212,066**, so source decreases **27.0%**;
actual new driver MSL remains unmeasured. Exports/metadata stay outside git in
`/private/tmp/t5-resolved-final-modules` and `t5-resolved-final-sizes.json`.
The largest VS has **zero** generic conversion calls versus 203. Its exact walk
has **one definition and one call**, from the buffer miss helper, rather than
437 access-site calls. The new profiler emits per-module sizes, helper definition/
call counts, forced-inline qualifiers and associated pair creation timings.
`isolated_module_compile_us` is explicitly null: Vulkan did not measure it.

**The requested non-inlined Metal fallback is NOT established.** SPIR-V helpers
already use `DontInline`, and none requests `Inline`. The installed converter
preserves their separate MSL definitions, but marks every helper `always_inline`.
This is confirmed in both supplied native dumps and new offline output. The
primary [SPIRV-Cross MSL prototype emitter](https://github.com/KhronosGroup/SPIRV-Cross/blob/main/spirv_msl.cpp#L11517)
unconditionally emits its force-inline qualifier for non-entry functions; its
function-control bitset is ignored. SPIR-V defines `DontInline` as a request,
not a guarantee ([function control](https://registry.khronos.org/SPIR-V/specs/unified1/SPIRV.html#_function_control)).
No supported MoltenVK runtime option to override that emitter was found. Direct
MSL submission is [not officially supported by MoltenVK](https://github.com/KhronosGroup/MoltenVK/blob/main/Docs/Whats_New.md).
No driver binary, converter, pin or build patch was modified to hide this limit.

**Proposal for supervisor:** if Metal still expands the shared miss/conversion
functions, test a vendor change respecting `DontInline` with module-private
`static` non-inlined helpers, retaining ordinary forced inlining elsewhere.
It needs actual Metal library/linking tests: upstream's comment cites linkage
problems as the reason for forced inlining. It must preserve descriptor/fault
semantics and pass the same pixel, fault-prefix and private 564 gates. This is
not implemented here; workers may not edit `tools/pins` or `tools/build/patches`.
The 2 s target is not declared met by source size, call count or this proposal.

### Validation and exact reruns for this follow-up

CPU gates: runtime **135 passed**, Vulkan **9 passed**, selected compiler **29
passed**; every compiler GPU target also builds with `--tests --no-run`. New CPU
checks cover resolved spans versus the exact word oracle across adjacent MAPs,
holes, partial permissions, alias clipping and remaps; reachable fetch calls,
loaded descriptors and V# padding; native 1D module validation; one publication
atomic and shared `DontInline` walk/conversion definitions. New ignored GPU
checks compare direct/page-walk pixels and publication, force an in-resource
mapping fault while preserving V# OOB zero behavior, and compare native 1D versus
software/CPU. Existing buffer/texture faults, batch rollback, feedback, label,
interrupt, setup text and cache tests retain their assertions. The profiler was
checked with authored fingerprints, helper qualifiers, repeated modules, paired
timings and device ordinal resets. No private shader bytes are stored in git.

Run the entire public runtime GPU suite, including the three new tests:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture
```

Run the unchanged two-second cold gate plus warm same-process replay, with a
fresh private shader-dump directory (preserve the preceding hybrid evidence):

```sh
mkdir -p /private/tmp/t5-resolved-native-msl
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
MVK_CONFIG_SHADER_DUMP_DIR=/private/tmp/t5-resolved-native-msl \
MVK_CONFIG_PERFORMANCE_TRACKING=1 MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=2 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-resolved-native-564.log 2>&1

python3 tests/orbis/opgpu_pipeline_profile.py \
  /private/tmp/t5-resolved-native-564.log /private/tmp/t5-resolved-native-msl \
  > /private/tmp/t5-resolved-native-564-profile.json
```

Retain the explicit gate failure if it misses; a separate run without only that
measurement variable can collect the warm pass, without weakening correctness.
The r9, r11, setup layout/text commands in the original section below remain
required. Compiler GPU gates now include buffer rules/formats and calls:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test images -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test buffer_rules --test buffer_formats --test calls --test differential --test float_cases \
  -- --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test buffer_rules setup_liverpool_buffer_bases_gpu_match_known_addresses \
  -- --ignored --exact --test-threads=1 --nocapture
```

For another private CPU export use the native/array audit command below with a
new output path, e.g. `/private/tmp/t5-resolved-audit-export`. Current private audit
results remain 13 r10 modules / seven pairs; the six-file r12 audit has 15 modules
with its conservative float-content fallback. New pipeline cardinality, actual
MSL bytes, paired native times and submit wall time must be measured by the Metal
commands above. Reuse the original S24 command below with a new output directory
and the new `opgpu`, persistence unset and admission tails enabled, after GPU gates.

---

2026-10-27. **OWNER DECISION:** common, representable 2D textures use native
host images; remaining cases retain the software texture unit. This implements
the decision supplied in the task. `bd prime` / `bd show op-xe1.13` could not
open the embedded Dolt lock in this sandbox; the issue was not closed or changed.
No architecture/ADR, kernel, transport, Sony-data or disk-cache change is included.

**Status:** implemented candidate, CPU validation passes; native Metal pixel,
completion and timing gates are **OPEN**. The private GPU attempt cannot create a
Vulkan instance (`ERROR_INCOMPATIBLE_DRIVER`). Source-size/conversion results below
are measurements, not a claim that the two-second native compilation target passes.
No console probe or S24 was run, and no commit was made.

## Measurement and remaining compilation risk

The supervisor's round-18 native run is
`/private/tmp/t5-r18-native-564.log`, with private MSL dumps in
`/private/tmp/t5-r18-native-msl`. The profile tool confirms **8 pipelines**,
**89,625,873 us** total creation time, **46,426,805 us** maximum creation time,
**13 modules**, **5,636,176 SPIR-V bytes** and **4,409,142 actual driver MSL bytes**.
The failed cold replay test took **92.90 s**, including capture/test overhead.

A CPU audit of the healthy r10 submit 564 still has 72 draws, seven main/fetch
shader pairs and 13 exact translated modules (27 former descriptor-specialized
keys). Native selection routes all 21 samples of the large PS, all nine samples
of the offset PS and the text shader's sample to native images. The query remains
software. The 1D textures retain their software implementation.

All candidate modules validate with `spirv-val` and convert with the installed
`MoltenVKShaderConverter -mv 3.0`. Audit IDs are first-occurrence ordinals, not
shader content. No captured bytes are included here.

| CPU audit | Total SPIR-V bytes | Total offline MSL bytes | Largest 2D sampling PS SPIR-V / MSL bytes | Sequential conversion us |
|---|---:|---:|---:|---:|
| Committed round 18, scalar | 5,636,176 | 4,339,517 | 1,523,988 / 1,226,689 | 804,341 (prior round) |
| Hybrid, scalar diagnostic | 3,744,244 | 2,909,443 | 351,656 / 259,297 | 503,620 |
| Hybrid, preferred register arrays | 4,327,652 | 3,212,066 | 440,900 / 307,375 | 578,194 |

Fresh guarded exports and numeric measurements are outside git at
`/private/tmp/t5-hybrid-guarded-{scalar,array}-modules` and matching `-sizes.json`.
Offline conversion uses different options from the full driver pipeline path;
its CPU time and output sizes must not be substituted for Metal compile time.
The six healthy r12 captures independently retain 14 modules/seven pairs versus
18 former keys and pass the CPU equality/validation audit.

Native 2D alone cannot prove the latency target: the supplied native trace also
has a **2,747,087 us buffer-only pipeline**, and a **26,287,152 us pipeline with a
1D sampling PS**. Those programs do not use the new 2D path. Hybrid mode on
MoltenVK therefore prefers the existing, previously reviewed exact register-array
lowering, with the scalar representation retained for diagnostic comparison and
as the opposite compiler-failure retry. This changes register representation,
not instructions, MODE, arithmetic, memory/fault semantics or runtime values.
The lowering already keeps the index runtime-dependent through the ABI's zero
push word; it prevents trivial register promotion. Its source is larger, and a
Metal latency benefit is **a hypothesis requiring measurement**, not established
by the table. `DrawEngine::scalar_registers = true` disables that preference for
differentials; `TextureMode::Software` retains the previous default representation.
Other Vulkan drivers keep the scalar preference.

New actual pipeline count, native `compile_us`, actual driver MSL size and submit
wall time are **unavailable here**. The replay now prints `pass`, `wall_us`,
pipeline/translation statistics, CPU texture selection and host image statistics
for each pass. Cold creations must equal distinct full keys; the same-process
second replay must create zero pipelines and hit once per executed draw. The
explicit two-second cold gate, labels, interrupt, no-fault, named no-output skips,
feedback/batch boundaries and fence-wait assertions remain intact.

## Native profile and exact fallbacks

The image compiler exposes an optional native-image ABI hook; other ABIs and
software differentials default to the existing unit. Graphics selects a route
for each instruction/resource/sampler tuple after ordinary descriptor admission.

The initial native profile is non-array **2D, level zero only**, equal min/mag
point or linear filters, standard repeat/mirrored-repeat/edge/border addressing,
and unpacked formats with device-supported Vulkan counterparts: 8/16-bit
UNORM/SNORM/unsigned/signed integers, 16/32-bit float, and 32-bit integers. Integer
linear filtering remains software. Linear native sampling requires at least eight
subtexel precision bits and the format's linear-filter capability; sampled-image
and transfer features, extents and the complete readable allocation are checked.

Loads, queries, comparisons, 1D/array/cube, multiple mip levels, mixed min/mag,
scaled/SNORM-OGL conversions, unsupported address modes/formats/device features,
partial/protected allocation coverage, oversize images and float contents with
NaN/infinity/subnormals retain software. Selection counters name the reason
(`native_image_type`, `native_load_query_compare`, `native_multilevel_lod`,
`native_address_mode`, `native_mixed_min_mag`, `native_number_format`,
`native_integer_filter`, `native_vulkan_format`, `native_device_format`,
`native_partial_mapping`, `native_texture_budget`, `native_float_special`, etc.).
These are backend choices, not draw skips or invented completions. Existing
admission refusals remain unchanged and named. Vertex-stage image execution
retains its existing refusal; descriptor layouts reserve independent VS/PS sets.

Linear sampling emits `OpImageSampleExplicitLod` at level zero. There is no
implicit derivative operation inside descriptor/EXEC selection. Point sampling
preserves the software texel-coordinate arithmetic, signed offsets and address
mapping and uses `OpImageFetch` from the native image; this avoids hardware
normalized-coordinate rounding at point-sample boundaries. Both paths preserve
operand and texel-domain finite guards, active-lane checks, descriptor equality
and T# destination selectors. Numeric SGPRs, descriptors, dimensions, base/pitch
and LOD/bias stay runtime data. Native texture data does not enter shader keys.

One/two-component uploads expand to RGBA with the correct typed default components.
This is necessary because Vulkan border replacement only replaces components
present in the image format, while our existing GFX model replaces all four
components. Identity image-view swizzles plus shader T# selection preserve that
ordering. See the primary Vulkan [border replacement rules](https://docs.vulkan.org/spec/latest/chapters/textures.html#textures-border-replacement)
and [sampler state rules](https://docs.vulkan.org/refpages/latest/refpages/source/VkSamplerCreateInfo.html).
The accepted chapter-15 maximum one-LSB filtered-pixel difference remains an
explicit differential gate; it is not inferred from format compatibility.

## Cache, resources and publication

The CPU cache key includes context and complete admitted T#. Physical backing
spans and range generations decide reuse, so remaps and readable aliases are
not confused. Untracked backings require reading/comparing bytes. A new version
is detiled using the admitted opgpu-tiling level-zero layout, given a fresh host
ID and immutable pixels. Idle CPU entries and host images have bounded caches;
prepared draws retain old versions even after eviction. A changed sampler uses
the same pixel version with a separate host sampler.

A host version owns a VkImage, identity VkImageView and coherent staging buffer;
VkSamplers are separately cached by full admitted sampler state. VS set 0 and PS
set 1 have one combined-image-sampler binding per distinct admitted pair, up to
16 per stage. The full pipeline key includes stage layout counts as well as
actual module words and existing fixed state. The layout follows Vulkan's
[descriptor binding rules](https://docs.vulkan.org/refpages/latest/refpages/source/VkDescriptorSetLayoutBinding.html).

The upload buffer is filled immediately while new and unreferenced, including
NPOT byte lengths. Mutable heap-upload cancellation must not remove these bytes
while leaving a cached image. Upload transitions/copies occur outside render
passes, once per uninitialized version per command buffer. An image becomes
ready only after confirmed completion. Descriptor pools, image/sampler references
and staging stay owned by the prepared draw through its fence; canceled work
leaves the image pending for a later upload. Unique pending image bytes count
against the existing batch memory limit. No per-texture fence wait is added.

Descriptor discovery already checks dirty resident-target aliases before reading
descriptors or texels. It still drains/publishes and rebuilds admission before
native snapshot creation. Buffer feedback guards remain active. Guest writes
and our own target/depth publication use the same physical backing generations,
invalidating native versions on the next use, including through another VA.
Target resize/reallocation, labels/EOP/flips and alias/feedback reads retain their
existing completion/publication boundaries. Guest-visible writes remain complete
before the releasing label/interrupt, with none afterward. Native upload is a
host-private read operation; it never publishes a guest completion.

`phase=textures` reports cumulative per-engine host image creations/hits,
descriptor sets and upload bytes staged on image creation, plus CPU detiles,
generation/byte hits, detiled bytes, native/software selections and fallback
reasons. Existing pipeline phase records report actual per-create time and SPIR-V
sizes. Existing batch counters count command buffers, waits and staged heap data;
texture staged bytes are additionally reported by the texture counters.
MoltenVK persistence remains disabled, including when its cache directory variable
is supplied. No shader/image/guest bytes are written into the repository.

## Validation and exact GPU gates

**PASS here:** 131 default runtime CPU tests, nine Vulkan CPU tests, 29 compiler
CPU checks (`--lib --test images --test errors --test page_walk`), r10 scalar and
array private CPU audits, six-file r12 CPU audit, all 26 guarded offline module
conversions, rustfmt and diff checks. GPU tests compile but cannot execute in this
sandbox. Six new ignored GPU tests cover:

- Native/software/CPU pixels for point/21-sample linear fixtures across four
  NPOT/tiled layouts, including scalar versus register-array native lowering.
- UNORM, SNORM, half/float and typed integer exports, including missing components.
- Signed texel offsets, repeat/mirror/edge, all three borders and R8 expansion.
- Guest write invalidation plus unchanged-image reuse.
- Primed native-image invalidation after our own target publication, with feedback
  retry, final pixels and label/interrupt checks.
- The software texel-domain coordinate fault and withheld completion boundary.

Run every public runtime GPU test (including existing batch/feedback, setup
layout, channel-order, cache/state and fault-prefix gates) on Metal:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture
```

Cold r10 performance gate and same-process warm replay. Use a fresh private dump
directory; the log/profile contains shader content only outside git:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
MVK_CONFIG_SHADER_DUMP_DIR=/private/tmp/t5-hybrid-native-msl \
MVK_CONFIG_PERFORMANCE_TRACKING=1 MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=2 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-hybrid-native-564.log 2>&1

python3 tests/orbis/opgpu_pipeline_profile.py \
  /private/tmp/t5-hybrid-native-564.log /private/tmp/t5-hybrid-native-msl \
  > /private/tmp/t5-hybrid-native-564-profile.json
```

The local attempt at this replay failed at instance creation. If the budget fails, retain
its failure/profile; remove only the explicit measurement budget for a separate
warm-pass diagnosis, never the correctness/completion assertions.

Private completion and page/text gates:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R9_DIR=/private/tmp/t5-setup-r9-s24/runs/setup-r9/opgpu-ibs \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r9_terminal_nop_executes_submit_541_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r11_gpu_predecessors_complete_before_damaged_submit_534 \
  -- --ignored --exact --test-threads=1 --nocapture

for test in private_setup_submissions_gpu_check_admission_and_label_ordering \
            private_setup_text_gpu_matches_cpu_line_positions_and_samples; do
  env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
  OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
    --test draws "$test" -- --ignored --exact --test-threads=1 --nocapture || break
done
```

Software compiler differentials remain required, including the retained exotic
texture cases and buffer/call instructions affected by the register representation:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test images -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test float_cases --test differential --test buffer_formats --test calls \
  -- --test-threads=1 --nocapture
```

CPU native audit, with a fresh output path; omit `OPGPU_KEY_AUDIT_ARRAYS` for the
scalar diagnostic. Exports are refused inside git or into an existing directory:

```sh
OPGPU_KEY_AUDIT_NATIVE=1 OPGPU_KEY_AUDIT_ARRAYS=1 RUSTC_WRAPPER= \
OPGPU_KEY_AUDIT_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_KEY_AUDIT_OUTPUT_DIR=/private/tmp/t5-hybrid-audit-export \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_translation_specialization_histogram_without_gpu \
  -- --ignored --exact --nocapture

/opt/homebrew/opt/molten-vk/bin/MoltenVKShaderConverter \
  -d /private/tmp/t5-hybrid-audit-export -si -mo -mv 3.0 -q
```

After GPU and performance gates, S24 can reuse the unchanged r9 kernel modules:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu

env -u OPGPU_PIPELINE_CACHE_DIR MAKEOBJDIRPREFIX=/private/tmp/t5-hybrid-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-hybrid-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-hybrid --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-hybrid-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

Measure per-submit compiler/execute latency and pipeline cardinalities, native
cache invalidation/hits, frames/page lifetime, clean scrolling text and background.
The stale-IB timing failure is not declared fixed until these native measurements
and completion/image gates pass. The supervisor owns any chapter-09 amendment.
