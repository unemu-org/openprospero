# T5 controller setup — op-xe1.12

## Round 18: structural texture paths and shared shader helpers

2026-10-27, following supervisor commit `1d4132e`. **MEASURED on Metal by the
supervisor:** all 40 public GPU tests, persistence-policy and r9/r10/r11/setup
private replays pass. Submit 564 creates **8 pipelines instead of 22**, but the
round-17 candidate takes **47.6 s** in `vkCreateGraphicsPipelines`, versus **4.85 s**
before runtime records. A single additional pipeline took about **15.6 s**.
The lower key count did not establish lower compiler work. This round keeps the
runtime data separation and reduces generated programs. **The native Metal timing
target remains OPEN** in this sandbox; no new native compile time is claimed.

### Measured shader expansion and candidate reduction

The healthy private r10 submit-564 capture supplies 72 draws and seven distinct
main/fetch-body pairs. A CPU audit of committed round 17 exports **13 modules**
to `/private/tmp/t5-r18-before`; the candidate exports **13 modules** to
`/private/tmp/t5-r18-after`. No guest shader bytes are stored in this note or git.
IDs below mean first occurrence in that audit, not guest code or native handles.
All modules pass `spirv-val` and convert successfully with the installed
`MoltenVKShaderConverter -mv 3.0`.

| Audit ID | Stage | Before SPIR-V bytes | Candidate SPIR-V bytes | Before offline MSL bytes | Candidate offline MSL bytes |
|---:|:---|---:|---:|---:|---:|
| 00 | VS | 7,396 | 7,008 | 6,924 | 6,568 |
| 01 | PS | 556,636 | 159,324 | 458,768 | 125,861 |
| 02 | VS | 2,337,152 | 869,800 | 1,972,824 | 652,544 |
| 03 | PS | 1,788 | 1,788 | 1,284 | 1,284 |
| 04 | VS | 3,303,816 | 1,250,104 | 2,868,765 | 950,998 |
| 05 | PS | 2,902,632 | 590,776 | 2,535,110 | 483,166 |
| 06 | VS | 24,292 | 17,128 | 21,995 | 15,167 |
| 07 | PS | 3,093,880 | 861,608 | 2,463,044 | 567,571 |
| 08 | VS | 266,312 | 104,560 | 263,450 | 97,783 |
| 09 | PS | 121,436 | 50,080 | 100,450 | 41,680 |
| 10 | VS | 266,540 | 104,788 | 263,614 | 97,942 |
| 11 | PS | 7,124,480 | 1,523,988 | 6,273,739 | 1,226,689 |
| 12 | PS | 332,720 | 95,224 | 253,162 | 72,264 |
| Total | | 20,339,080 | 5,636,176 | 17,483,129 | 4,339,517 |

**MEASURED here:** total SPIR-V is **72.3% smaller**, offline MSL **75.2% smaller**;
the largest PS is **7,124,480 → 1,523,988 SPIR-V bytes** and
**6,273,739 → 1,226,689 MSL bytes**. A sequential, single conversion pass over
all 13 modules took **4,856,482 → 804,341 us**, including converter-process startup.
The largest PS's conversion took **2,065,567 → 233,295 us**. These are CPU
SPIR-V-to-MSL conversion measurements, **not** the supervisor's Vulkan/Metal
compilation measurements. Offline converter options also differ from a complete
MoltenVK pipeline conversion configuration; actual driver MSL is measured by the
dump/profile command below. Smaller source does not prove the native latency target.

The field audit still has 13 structural keys / 13 exact modules versus 27 legacy
keys; every repeated structural key produces identical full SPIR-V words. r12's
six healthy captures independently retain 14 modules for seven pairs, versus
18 legacy keys. The new sparse addressing class does not add a module in either
private CPU audit. Candidate native pipeline count is not measured locally.

### Root causes and changes

Inspection identifies several avoidable expansions, not an implementation that
switches over all texture modes at runtime:

- Image/sampler structural keys already select component/number format, swizzle,
  coordinate type, mip expansion count, filters, clamp/address/comparison/border
  modes. LOD/bias *instruction use* is part of the keyed ISA. Those remain keyed.
- The numeric addressing plan emitted **all 28 XOR terms per texel**, including
  zero terms for linear layouts. The key now includes each level's tile footprint
  and sparse XOR support. Only nonzero terms are emitted; numeric coefficients,
  pitch, base and dimensions remain runtime data. Layout classes can therefore
  differ while two sizes/addresses in the same class reuse the translation.
- The image path called generic buffer conversion, which emitted every supported
  conversion followed by constant-valued selects. `image_to_reg` emits only the
  admitted width/number-format conversion, sharing its exact conversion helper.
  Generic V# buffer formats remain dynamic, with their existing validation.
- A point-filter sample generated four taps, weights and lerps; mip-disabled
  samples also generated unused level bodies and final interpolation. Point/load
  paths now emit one tap, 1D linear paths two taps, and 2D linear paths four.
  Unused mip bodies and lerps are omitted. Zero-weight memory guards, component
  conversion order, border/comparison behavior and active-lane guards remain.
- Exact quotient, generic buffer conversion, texture lerp/arithmetic and repeated
  FP add/mul/mad calculations now use module-local helpers instead of cloning
  expression trees. Type signatures and complete structural environments identify
  helpers. Native versus software add/mul classes stay separate; mad also keeps
  MODE and NaN policy. No fast-math, rounding or NaN policy is changed.
- Graphics MAP lookup, partial-page coverage and resident-feedback detection use
  one helper body per module. Every access still invokes it; results are not
  memoized across accesses. Alias-loop state is initialized on each invocation,
  feedback still records its refusal, and the original caller performs fault-stop.

The builder preserves/restores the caller's selected function/block and admits
only argument/constant/module-global references inside helpers. Helpers carry
`DontInline`; it is a compiler hint, **not a promise that Metal will retain calls**.
The offline MSL converter preserves the smaller source. Existing lookup loops
remain loops; mip/tap pruning follows structural reachability, rather than
changing numeric work or adding an unmeasured loop rewrite.

Pure runtime data remains dynamic: SGPR values, descriptor words, base addresses,
pitches, dimensions, numeric LOD/bias and address coefficients. The host still
admits current descriptors on every use and the GPU compares current SGPR words
with their private records. Complete native fixed-function keys and batch,
feedback, write-before-label/interrupt ordering are unchanged. There is no packet
skip, synthesized completion, persistence re-enablement or kernel change.

### Per-pipeline evidence and correctness gates

Every actual `vkCreateGraphicsPipelines` call emits `phase=pipeline_compile` with
an ordinal, success, wall `compile_us`, module IDs, stages, SPIR-V byte lengths
and FNV-1a fingerprints. These are diagnostics only; full equality still decides
cache hits. Measurements include conversion, library and native pipeline work;
hits create no records. The GPU regression checks the records' total against the
existing compilation counter. The private 564 replay retains cold creation =
distinct full keys, same-process warm creation = zero, no-fault, labels, genuine
interrupt, named no-output refusals and batch-order assertions. An optional
`OPGPU_MAX_SUBMIT_COMPILE_US` gate applies only to that test's cold pass and never
to runtime work admission/completion.

MoltenVK's supported
[shader dump configuration](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/Docs/MoltenVK_Configuration_Parameters.md#mvk_config_shader_dump_dir)
and [conversion implementation](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKShaderModule.mm#L374)
write matching `.spv`/`.metal` files. The new read-only
`tests/orbis/opgpu_pipeline_profile.py` joins these to the per-pipeline log by
actual SPIR-V fingerprint/size and reports numeric JSON; missing MSL stays
explicitly missing. Shader logging/dumps must remain outside git. `MVK_CONFIG_DEBUG`
is unnecessary for file dumps and would put shader source in the log.

**PASS here:** 126 default runtime tests, eight Vulkan CPU tests, 26 compiler CPU
checks (`--lib --test images --test errors`), three page-walk checks, both private
CPU audits, all 13 offline conversions, rustfmt and diff whitespace checks.
The profiler was checked with authored fingerprints, timings, module-size joins,
device ordinal reset and missing-data cases. New CPU tests check that point
sampling emits only its admitted conversion with no lerp and exercise 54 format
boundary cases through validation/interpreter execution. A new ignored GPU
counterpart compares those 54 formats at signed, normalized, half/float, zero and
NaN boundaries. The existing runtime reuse test now checks equality within
addressing classes and distinct structural classes, including size/LOD changes,
filter change, pixels, labels/interrupts and timing-record accounting.

**OPEN on Metal:** the new GPU test reaches instance creation and fails solely
with `ERROR_INCOMPATIBLE_DRIVER`. `xcrun --find metal` locates a launcher, but
actual invocation reports a missing Metal Toolchain, so an offline native compile
could not supply replacement measurements either. The **below-4.85 s** native
compile target and complete GPU results require the supervisor gate below; the
explicit target command uses 2 s. No toolchain download, console probe or live
S24 was run. `bd prime` still reports the embedded Dolt lock inaccessible; no
issue closure, commit, push, architecture or ADR edit was performed.

### Exact reruns

All public runtime GPU tests, including structural-class reuse:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture
```

Cold native 564 compilation target and same-process warm replay. The supported
shader dump directory is deliberately private and should be fresh for this run:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
MVK_CONFIG_SHADER_DUMP_DIR=/private/tmp/t5-r18-native-msl \
MVK_CONFIG_PERFORMANCE_TRACKING=1 MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=2 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-r18-native-564.log 2>&1

python3 tests/orbis/opgpu_pipeline_profile.py \
  /private/tmp/t5-r18-native-564.log /private/tmp/t5-r18-native-msl \
  > /private/tmp/t5-r18-native-564-profile.json
```

If the timing target fails, the log still contains all cold creation measurements
and the profile tool can report them. Remove only the explicit test budget to
collect the warm pass as well; do not weaken no-fault/pixel/completion assertions.
Reuse round 17's exact r9/r11 private commands with persistence unset. The
setup colour/depth/label and text-oracle gates are:

```sh
for test in private_setup_submissions_gpu_check_admission_and_label_ordering \
            private_setup_text_gpu_matches_cpu_line_positions_and_samples; do
  env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
  OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
    --test draws "$test" -- --ignored --exact --test-threads=1 --nocapture || break
done
```

Compiler GPU gates (the image command includes the new all-format differential;
float cases and exhaustive buffer loads cover the shared exact arithmetic):

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test images -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test float_cases --test differential --test buffer_formats --test calls \
  -- --test-threads=1 --nocapture
```

Private CPU size audit; choose a new output directory (existing paths are refused
and files use exclusive creation). `OPGPU_KEY_AUDIT_FILES` retains its previous
optional comma-separated capture list. The default is healthy r10 submit 564:

```sh
OPGPU_KEY_AUDIT_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_KEY_AUDIT_OUTPUT_DIR=/private/tmp/t5-r18-audit-export RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_translation_specialization_histogram_without_gpu \
  -- --ignored --exact --nocapture

/opt/homebrew/opt/molten-vk/bin/MoltenVKShaderConverter \
  -d /private/tmp/t5-r18-audit-export -si -mo -mv 3.0 -q
```

After the GPU and timing gates, round 17's S24 command can reuse the r9 modules
with the newly built `opgpu`, persistence unset and admission tails enabled.
Compare actual per-pipeline sizes/times, total compile/execute latency, remaining
slow submits and buffer reuse, page lifetime and text/background rendering. The
remaining latency/IB-reuse failure is not considered fixed by source-size counts.

---

## Round 17: runtime resource records and no MoltenVK disk cache

2026-10-27, after supervisor commit `9e738ad`. **MEASURED by the supervisor:**
the batching correction passed 39 public and 8 private Metal tests. Without
persistence, r13b keeps the setup page until about frame 200/211, renders the
animated background and clean multilingual scrolling text. The removed text
interleaving is consistent with the resident-feedback/publication explanation.
It does not establish console semantics for the still-ASSUMED terminal NOP.
Submit 1272 eventually faults on reused IB storage; it remains rejected.

### Persistence policy: the previous MoltenVK recommendation is withdrawn

**MEASURED r13:** `OPGPU_PIPELINE_CACHE_DIR` supplied a 140,145,694-byte cache.
Device preparation took **258,033,580 us**, and the runtime completion timeout
killed transport on submit 1. The cache is actively harmful on this driver.
MoltenVK's MSL cache loading/library compilation discussed in round 16 explains
why blob size did not imply a warm native pipeline cache.

`PipelineStore::new` now ignores the variable on MoltenVK **before directory
validation, creation, reading or saving**. It reports the ignored setting and
`persistence_disabled_moltenvk=true`; `persistent_bytes_loaded` must remain zero.
Apple hosts fail closed even if an older driver lacks driver identification,
including Apple hosts with Intel/AMD GPUs. Elsewhere the supported Vulkan
[driver identification property](https://docs.vulkan.org/refpages/latest/refpages/source/VkPhysicalDeviceDriverProperties.html)
identifies MoltenVK. In-process translation, shader-module, pipeline and
empty-initialized Vulkan driver caches remain enabled. Other Vulkan drivers
retain the existing opt-in path outside git and UUID/header validation.
The persistence GPU test now checks this driver policy, including harmless
`save_pipeline_cache` on MoltenVK. No native Metal API or undocumented setting
is introduced. `graphics/protocol/SPEC.md` records the policy.

### What the available captures actually measure

The r13b final backend counters are **692 modules/translations, 10,688 translation
hits, 686 pipelines, 5,004 pipeline hits and 338,507,582 us in pipeline creation**.
The owner measured 595 seconds of execution and 92 submits above one second.
The inventory logs contain **10 shader-address/launch pairs**, with 10 VS and
10 PS main addresses. Address counts alone do not establish distinct code hashes.

Extracting nonzero creations from `phase=draw_batch` yields:

| New pipelines in a log row | Rows | Pipelines |
|---:|---:|---:|
| 1 | 7 | 7 |
| 2 | 1 | 2 |
| 3 | 1 | 3 |
| 5 | 1 | 5 |
| 12 | 9 | 108 |
| 17 | 33 | 561 |
| Total | 52 | 686 |

r13b has raw root captures, but no mapped `.opgpdump` shader/descriptor snapshots.
Its raw roots do not capture the complete nested execution/resource data needed
to reconstruct all 686 translation keys. A retrospective field histogram for all
686 would therefore be invented. The new live histograms below fill that gap.
The available r10/r12 mapped evidence supplies reproducible CPU measurements.

**MEASURED here, r10 submit 564:** CPU admission and exact SPIR-V comparison over
72 draws and 7 distinct code/fetch-body shader pairs gives:

| Component | Distinct observed fingerprints |
|---|---:|
| Legacy complete translation key | 27 |
| New structural key / actual SPIR-V modules | 13 / 13 |
| Main code | 12 |
| Main code VA | 14 |
| Fetch-code bodies / fetch-address sets | 2 / 4 |
| Resource addresses | 19 |
| Resource dimensions | 15 |
| Raw resource catalogues / structural catalogues | 19 / 6 |
| Raw sampler catalogues / structural samplers | 6 / 5 |
| Runtime user SGPR arrays | 39 |

The earlier Metal replay created 27 modules and 22 pipelines for this same
submit. This audit measures **13 modules**, not a new measured Vulkan pipeline
count. Every occurrence of the same structural key produced exactly identical
SPIR-V; hashes are only histogram summaries. Across r12 captures 00–05, another
CPU audit covers 27 draws / 7 shader pairs, with 18 legacy keys and 14 actual
modules / structural keys. GPU timing and full r13b-scale counts remain OPEN.

### Structural program keys and per-draw values

The root specialization was in the image lowering: exact raw T#/S# comparison
constants, addresses, dimensions, mip pitches/offsets, LOD numbers and the
AddrLib-derived XOR plan were embedded in SPIR-V. The graphics ABI also embedded
code/fetch VAs and keyed inactive stage I/O. Runtime user SGPR values and V#
buffer fetch contents were already loaded dynamically; they are not newly
claimed as the cause.

The graphics ABI now uses the existing 96-byte push range's last 32 bytes for
two code VAs and two private per-stage record pointers. Each record contains
ordered fetch targets followed by the exact admitted image/sampler values and
numeric layout/LOD facts. Records are eight-byte aligned, uploaded at the draw's
ordered use, retained with batch uploads, and included in prefix restoration.
They are native private storage, never an extension of a submitted guest IB.
Private records do not reduce the guest mirror budget; exceptional heap growth
retains the previous heap until confirmed batch completion. Empty records do
not produce zero-sized transfer regions.

The changes preserve these separations:

- **Runtime data:** code/fetch VAs, user SGPR values, complete admitted descriptor
  words, base addresses, dimensions/pitches, numeric minimum/maximum LOD and bias,
  mip offsets and all 28 checked layout basis vectors. The same structural
  program reads new values on every draw/cache hit.
- **Program structure:** reachable instructions/offsets and ordered fetch bodies,
  allocated launch registers and float mode, active stage I/O and interfaces,
  PS colour export format / early-depth semantics, VS clip convention, resource
  format/component/swizzle/dimensionality/mip-expansion count, and sampler
  filtering/clamp/comparison/border modes that change the emitted program.
- **Pipeline state:** every fixed-function field from the actual Vulkan create
  recipe stays keyed. Viewport, scissor, blend constants, stencil reference and
  depth bias retain their existing dynamic-state treatment.

The generic compiler receives values through new defaulted `HostAbi` hooks;
non-graphics ABIs retain static values. Graphics registers the ordered subroutine
table even on translation-cache hits. Runtime target comparisons and return/PC
checks replace specialization by an absolute subroutine address. Code bytes,
body changes, allocation and actual program structure still separate keys.
Full equality-checked keys decide cache reuse; telemetry hashes never do.

Admission still reads current code, resource tables and descriptor fields.
The GPU compares actual T#/S# SGPR words against the **current private record**,
then uses the admitted structural conversion/addressing program. Unexpected
values still fault. MAP permissions, scalar OOB rules, feedback guards, target
publication, shader-fault recovery and write-before-label/interrupt ordering are
preserved. Known texture aliases still drain before discovery/execution; dynamic
buffer feedback still rejects its speculative result and publishes/retries.
There is no new draw refusal, forged completion, parser workaround or kernel
change. The remaining IB-reuse fault is not skipped.

### Diagnostics and regression gates

On a submit that creates pipelines, `phase=cache_key_fields` reports cumulative
cardinalities for **every named native pipeline key field**, including both shader
modules, formats, vertex descriptions, raster, blend and depth/stencil fields.
It also reports translation component cardinalities and field-change counts
between uses of the same main code/stage: raw versus structural I/O/resources,
addresses, dimensions, sampler values, code, launch and fetch bodies/targets.
Translation field/group sets cap at 16,384 and report saturation. No guest bytes
or raw descriptor values are logged. More than **8** pipeline creations in one
submit emits a warning with context, submit ID and compilation time. Eight is a
diagnostic threshold, not a work limit or a reason to refuse/complete a submit.

New CPU regression: eight authored cases vary code/fetch and texture addresses,
SGPRs, sizes, linear/micro/macro layouts, numeric LOD and inactive I/O. Both modules
are byte-identical across those cases. A sampler-filter change in the same ISA
changes the PS module, while preserving the VS module. Existing format, launch,
clip/early-depth and full native fixed-state key checks remain.

The GPU counterpart requires **one pipeline/two translations across eight
runtime-only cases**, correct nonuniform pixels, no faults/skips and genuine
label/interrupt delivery. A ninth case changes the filter mode and requires a
second pipeline/third translation. Existing private cold-distinct-key equality
and same-process zero-new-pipeline assertions remain unchanged.

**PASS here:** 126 default runtime tests, 8 Vulkan CPU tests, and 24 compiler CPU
checks (`--lib --test images --test errors`), plus both private CPU key audits.
Changed Rust files pass rustfmt and the diff passes whitespace checks.
**OPEN on Metal:** this sandbox cannot create a Vulkan instance
(`ERROR_INCOMPATIBLE_DRIVER`). The compiler's unignored GPU calls/buffer-format
tests hit that same prerequisite failure; no shader mismatch was measured.
All runtime GPU tests compile. No new S24 timing, page repair or native pipeline
count is claimed before the GPU/live gates below.

### Exact commands

Public Metal gate (includes all previous public cases and the new reuse test):

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture
```

Negative persistence gate: deliberately supply a path; MoltenVK must ignore it,
report the disabled policy and load zero bytes, including on the second device:

```sh
OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-cache-must-be-ignored RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_pipeline_cache_persistence_respects_driver_policy \
  -- --ignored --exact --test-threads=1 --nocapture
```

Private Metal gates:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture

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
```

Compiler GPU differentials for image math/addressing and PC/call/return behavior:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test images -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test calls --test buffer_formats -- --test-threads=1 --nocapture
```

Reproduce the private CPU histogram independently of Metal:

```sh
OPGPU_KEY_AUDIT_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_translation_specialization_histogram_without_gpu \
  -- --ignored --exact --nocapture
```

`OPGPU_KEY_AUDIT_FILES` may list comma-separated complete `draw-textures-*.opgpdump`
files within that directory. Its default is healthy r10 `draw-textures-05.opgpdump`;
do not include a known corrupted admission as a healthy shader workload.

After the Metal gate, the next S24 can reuse the r9 modules:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu

env -u OPGPU_PIPELINE_CACHE_DIR MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r14-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-setup-r14-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r14 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r14-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

Compare created pipelines/modules and `cache_key_fields` cardinalities with
actual code pairs and structural classes, compiler and total RTTs, remaining slow
submits, the producer/descriptor generations, text/background and black frames.
Remaining CPU scans, raster cost and readback/detiling still require measurement;
removing specialization alone does not establish retail-scale latency.

No Sony payloads were added to git; no console probe, S24 run, architecture/ADR
edit, commit or bead closure was performed. `bd prime` still cannot access the
embedded Dolt lock (`openat LOCK: operation not permitted`), so issue notes could
not be updated here.

---

## Round 16: repair batch dependencies and qualify MoltenVK persistence

2026-10-27, following supervisor commit `7497c32`. **MEASURED on Metal by the
supervisor:** the seven failures in `/private/tmp/batch-fail.txt` cover mirror
reuse, dynamic feedback, texture aliases and private r9/r10 target reallocations.
This round changes host graphics/runtime code only. Metal validation remains
**OPEN** here: both default discovery and explicit MoltenVK ICD selection fail
at instance creation with `ERROR_INCOMPATIBLE_DRIVER` in this sandbox.

### Root corrections

- **Attachment allocation boundary:** the runtime already drains/publishes a
  changed resident surface, but staged the next draw's heap uploads before
  `load_target`. The backend mistook those uploads for outstanding image work
  and returned `target resize requires batch completion`. Allocate/LOAD the new
  target after the drain and **before** its heap uploads. The backend also
  distinguishes image references from heap uploads and retains referenced old
  images until completion instead of producing that fault. Existing resident
  colour/depth changes still drain and publish before reallocation.
- **Known texture feedback:** descriptor discovery now checks the admitted
  texture allocation against all readable resident aliases, before queuing the
  dependent draw. It requests the existing publish/retry path, then rebuilds
  discovery against published memory. The shader guard still protects dynamic
  buffer reads that discovery cannot resolve. No sampling result from an
  uncompleted predecessor becomes guest-visible.
- **Deferred dynamic feedback:** recovery already rejected the speculative
  result, reconstructed/published the good prefix, then retried the suffix
  synchronously. That publication removed the alias before the retry, losing
  the retry counter. Count the first rejected draw's actual GPU feedback flag
  at recovery. A zero counter by itself did not establish absent publication;
  the regression now also checks output pixels. Known texture aliases require
  zero speculative recovery waits; dynamic feedback still requires one.
- **Upload validity after recovery/cancellation:** the CPU mirror can advance
  beyond GPU bytes that prefix recovery restores or admission cancels. Record
  the affected buffer ranges and reupload them on the next use, including known
  batch failures. Do not invalidate every unchanged page. Uploads before the
  rejected draw are part of prefix reconstruction; only the undone suffix is
  invalidated. Heap replacement still invalidates the whole mirror by generation.
- **MAP layout changes:** rebuild exact permission/page tables, relocate them
  using the retained heap base, and compare rebuilt pages with the old immutable
  prefix. Never compare against the old launch/status tail: a newly mapped zero
  page over that tail must overwrite real GPU launch bytes even when the CPU
  snapshots both contain zero. The private tail is regenerated on every draw.
  Aligned upload ranges are merged, so full uploads plus address fixups are
  neither copied nor counted twice. Dirty backing pages still refresh/upload;
  unchanged layout/revision still avoids reads. Live RAM retains the fresh
  volatile comparison scan; no unsupported live dirty-generation claim is made.

Labels, EOP timestamps, release writes, waits, barriers and submit/flip eligibility
retain their existing completion/publication boundaries. Root/nested command
reads drain through resident physical aliases. The prefix finishes its colour,
depth and scalar stores before its notification; no deferred prefix work remains
behind that notification. No new skipped draw or relaxed fault/pixel assertion is
introduced.

New regressions cover exact texture dependencies without a GPU, selective
cancelled/undone uploads, merged/aligned transfers, and a simulated GPU mirror
across UNMAP/remap with poisoned launch bytes followed by a dirty-page write.
The GPU resize test draws to **64×64 → 128×64 → 64×64** without an intervening
EOP, checks both guest allocations and the final interrupt, and requires three
publication intervals/fences. A CPU audit verifies those fixture extents.
Existing incremental-upload thresholds and private exact-key assertions remain.

### MoltenVK: the 42 MB blob is source/conversion persistence

The installed Homebrew receipt reports **MoltenVK 1.4.2**. The r12b backend log
contains `persistent_bytes_loaded=42610046`, `pipelines_created=189`,
`compile_us=116098173`, and translation `compile_us=517875`. Thus the bulk of
this measured cost remains below translation. `compile_us` measures the whole
`vkCreateGraphicsPipelines` call, including driver lookup and library/pipeline
compilation; it is not a counter of Metal compiler cache misses.

MoltenVK's [runtime guide](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/Docs/MoltenVK_Runtime_UserGuide.md#shader-loading-time)
describes disk persistence of MSL. Its
[pipeline serialization](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKPipeline.mm#L2447)
contains the shader key, conversion configuration/result metadata and optionally
compressed MSL. It does not serialize native pipeline objects.
[Restoring a shader library](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKShaderModule.mm#L191)
decompresses the source and calls `compileLibrary`/`newMTLLibrary`. **Inference:**
the observed large blob and long Metal compilation are compatible; loaded byte
count cannot establish a native binary hit, or even that every required
conversion variant was present. Same-device Vulkan object hits remain useful.

Apple documents a real cross-run compiled-function path using
[Metal binary archives](https://developer.apple.com/documentation/metal/creating-binary-archives-from-device-built-pipeline-state-objects):
collect pipeline descriptors, serialize an archive, reopen it and attach it to
subsequent Metal pipeline descriptors. MoltenVK 1.4.2's published configuration
and pipeline creation path expose no supported archive attachment/persistence
option for Vulkan callers. The checked upstream `main` configuration/pipeline
source also has no `MTLBinaryArchive`/`binaryArchives` integration. This is an
inspection result for these versions, not a claim about future MoltenVK releases.

The documented [configuration parameters](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/Docs/MoltenVK_Configuration_Parameters.md)
include `MVK_CONFIG_SHADER_COMPRESSION_ALGORITHM` (MSL source compression),
`MVK_CONFIG_SHADER_DUMP_DIR` (diagnostic files) and
`MVK_CONFIG_SHOULD_MAXIMIZE_CONCURRENT_COMPILATION` (compiler concurrency).
None supplies a persistent compiled-function archive. Changing fast-math or
shader conversion settings is not an equivalent cache optimization and may
change results. The [MSL submission header](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/API/mvk_private_api.h#L373)
explicitly says direct source/compiled MSL submission is not officially
supported. Its compiled-code magic value is therefore not a supported shortcut
for this renderer.

**Decision:** retain the existing supported Vulkan cache; implement no native
archive shim or undocumented cache environment setting. A supported MoltenVK
archive integration would need an upstream API/implementation change. That is
follow-up evidence for the supervisor; no library pins or backend architecture
are changed here. Diagnostic reruns may add
`MVK_CONFIG_PERFORMANCE_TRACKING=1 MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=2`
to separate MSL conversion, library and native pipeline costs. These settings
measure work; they do not supply the missing persistence.

### GPU test boundary audit

Every GPU-ignored draw test was checked against the dependency paths below.
This is a source audit; it does **not** claim execution on Metal. CPU-only private
shader/descriptor/geometry audits keep their original inputs and admission rules.

| GPU test | Boundary checked |
|---|---|
| `private_setup_r11_gpu_predecessors_complete_before_damaged_submit_534` | Finish all writes before terminal interrupt; damaged subsequent admission stays rejected. |
| `fractional_y_edge_checks_both_pixel_centers` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `colour_rounding_checks_both_round_modes` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `partial_maps_reach_pixels_and_protected_word_withholds_eop` | Mapped/protected read faults: no commit or trailing EOP; publish only preceding good draws. |
| `raster_culling_and_face_select_the_actual_triangle` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `private_compositor_clear_executes_with_ci_state` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `add_tid_descriptors_refuse_before_pixels_and_preserve_eop` | Shader status gates commit; prefix reconstruction precedes named refusal and permitted EOP. |
| `nonfinite_positions_and_reciprocals_refuse_before_pixels_and_preserve_eop` | Shader status gates commit; prefix reconstruction precedes named refusal and permitted EOP. |
| `rectangles_interpolate_blend_and_preserve_eop` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `final_review_blend_bypass_writes_source_rgba_over_opaque_black` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `vintrp_p1_and_p2_have_distinct_results_and_perspective_weights` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `private_rectangle_headless_replay_changes_nonuniform_pixels` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `rectangle_flat_last_and_linear_inputs_follow_state` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `resident_draws_preserve_blend_refusal_fault_and_eop_boundaries` | One healthy interval; rejected/faulting draw restores prefix and CP state; incremental uploads. |
| `resident_target_resize_publishes_before_reallocation_and_return` | Publish before each resize, retain image owners through completion, then LOAD the replacement. |
| `dx_clip_space_selects_the_real_homogeneous_depth_volume` | D16 resident tests/writes retain order; colour/depth publication before EOP and attachment changes. |
| `resident_feedback_is_retried_before_consuming_stale_target_bytes` | GPU guard rejects dynamic feedback; publish prefix, retry suffix; count the actual feedback flag. |
| `resident_mid_submit_eop_observes_cpu_vertex_writes` | EOP drains/publishes before callback; subsequent CPU page writes refresh the mirror. |
| `final_review_cached_heap_remap_clears_former_launch_tail` | MAP rebuild reuses only immutable pages; former launch bytes must be overwritten. |
| `textured_rectangles_sample_guest_pages_and_preserve_narrowed_fragments` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `texture_permission_fault_withholds_the_draw_and_eop` | Mapped/protected read faults: no commit or trailing EOP; publish only preceding good draws. |
| `private_texture_headless_replay_changes_nonuniform_textured_pixels` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `textured_active_branch_preserves_other_fragments_after_exec_restore` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `resident_texture_alias_is_published_before_sampling` | Known T# allocation ends the interval before queuing the sampler; fresh discovery after publication. |
| `private_texture_blend_matches_cpu_probe_over_black` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `resident_target_writeback_updates_admitted_root_commands` | Root alias drains and patches owned future commands before consumption. |
| `setup_layout_gpu_pixels_match_cpu_for_linear_micro_and_macro_textures` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `setup_index2_gpu_matches_offset2_pixels_and_disabled_depth_comparisons` | D16 resident tests/writes retain order; colour/depth publication before EOP and attachment changes. |
| `setup_padded_buffer_depth_gpu_matches_unpadded_writes` | D16 resident tests/writes retain order; colour/depth publication before EOP and attachment changes. |
| `setup_d16_gpu_comparisons_and_depth_only_writeback` | D16 resident tests/writes retain order; colour/depth publication before EOP and attachment changes. |
| `setup_batched_depth_visibility_and_single_fence` | D16 stays resident within one interval; read/write barrier between draws; one final fence. |
| `setup_1d_half_float_gpu_matches_cpu` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `setup_rgba_render_target_gpu_feedback_preserves_channel_order` | Known alias publication before sampling, preserving RGBA/BGRA conversion at publication/LOAD. |
| `private_setup_submissions_gpu_check_admission_and_label_ordering` | Captured mixed colour/depth/resize/alias work publishes before each LABEL callback. |
| `setup_blend_gpu_distinguishes_shared_and_separate_alpha_factors` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `setup_background_gpu_refresh_erases_previous_frame_content` | Previous submit is drained; dirty texture pages refresh/upload before next background draw. |
| `setup_timestamp_gpu_samples_after_target_writeback` | Sample timestamp only after completed colour/depth publication, then release scalar/event. |
| `setup_d16_gpu_prepass_equal_colour_pass_shares_guest_depth` | Colour/depth-only attachment change publishes depth before replacement LOAD. |
| `setup_depth_before_shader_gpu_killed_fragments_and_label_ordering` | Early/late D16 semantics preserved; both attachments published before every LABEL. |
| `setup_texture_buffer_descriptor_gpu_ignores_padding` | Successful attachment writes drain before EOP; original raster/texture/blend pixel oracle and named refusals retained. |
| `setup_gpu_fault_then_valid_draw_and_flip_recovers` | Fault restores/publishes only good prefix; discard cancelled uploads; later submit/flip recovers. |
| `setup_texture_buffer_descriptor_gpu_reports_interp_fault` | Faulted draw never commits colour/depth or trailing EOP. |
| `private_setup_text_gpu_matches_cpu_line_positions_and_samples` | Captured text positions/texels remain under CPU oracle; target publication before dependencies. |
| `private_setup_r9_terminal_nop_executes_submit_541_and_completion_interrupt` | Resize/alias/label boundaries; bounded NOP exhaustion; real completion interrupt. |
| `private_setup_r10_live_budget_executes_submit_564_and_completion_interrupt` | Resize/alias/label boundaries; live work budget; real labels/interrupt. |
| `private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt` | Same boundaries; exact cold keys, zero second-pass creations, no speculative recovery; fence count bounded by dependencies. |
| `setup_pipeline_cache_reuses_dynamic_state_and_separates_fixed_state` | Batching retains prepared immutable pipeline and dynamic state per draw. |
| `setup_pipeline_cache_persists_and_loads_driver_data` | Drain before shutdown/save; next device reads driver source cache; no native-hit assertion. |

Audit covers **49 GPU tests**; existing assertions were not weakened.

### Validation and exact Metal commands

**PASS here:** 125 default runtime tests (40 library, 47 draw CPU, 5 display,
33 execution), 7 Vulkan CPU tests, formatting of changed Rust files and
`git diff --check`. All 49 GPU tests compile. **OPEN:** actual Metal execution,
including all seven reported failures and the new resize regression. No claim
is made that the live setup page or its interleaved text is repaired.

Run all authored GPU tests, including every reported authored failure and both
pipeline-cache tests:

```sh
OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture
```

Then both failing private replays and the no-post-interrupt-store sequence:

```sh
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture

OPGPU_SETUP_R9_DIR=/private/tmp/t5-setup-r9-s24/runs/setup-r9/opgpu-ibs \
OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r9_terminal_nop_executes_submit_541_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture

OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r11_gpu_predecessors_complete_before_damaged_submit_534 \
  -- --ignored --exact --test-threads=1 --nocapture
```

The r10 cache command performs both replays on the same device and preserves
cold-created = distinct keys / second-created = zero, no-fault, label, timestamp
and interrupt assertions. The r11 command intentionally rejects damaged submit
534 after checking the preceding healthy submissions' write/interrupt ordering.

After the Metal gate, a fresh S24 run can reuse the r9 modules; no kernel changes:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu

OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache \
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r16-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-setup-r16-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r16 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r16-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

No console probe or S24 run was executed. No Sony payload, architecture/ADR edit,
commit or bead closure is included. `bd prime` cannot open the existing embedded
Dolt database (`openat LOCK: operation not permitted`), so issue notes could not
be updated in this sandbox.

---

## Round 15: batch draws and update the mirror by physical dirty ranges

2026-10-27, after the supervisor committed round 14. **MEASURED on Metal by
the supervisor:** r10 submit 564 improved from 64 seconds to 11.3 seconds cold
and 5.2 seconds with the driver cache warm. Pipeline compilation accounts for
4,850,707 microseconds cold and 80,379 warm. There are **72 executed draws,
22 created pipelines, 50 pipeline hits, 27 modules and 117 module hits**.
The earlier “less than one quarter” assertion was arbitrary and is removed.
The warm profile is `/private/tmp/prof-564-warm.txt`: mirror/backing copies,
per-draw fence waits, full-buffer diff scans/allocation, and detiling remain.
These are host measurements, not console evidence about a new PM4 rule.

### Exact cache regression

`PipelineStore` now counts distinct successful pipeline keys used during each
submit. Failed native compiler keys retain their separate failure counters;
they are not bound pipelines. The private GPU regression runs the same dump
twice with fresh runtime/page images while retaining **one DrawEngine and Vulkan
device**. It requires:

- Cold object cache: created pipelines equal distinct full keys, with at least
  one key. A preloaded driver blob does not supply Vulkan pipeline objects.
- Second replay: **zero new pipelines**, and one pipeline hit per executed draw.
- Both passes: no fault, the original 81 labels, the stored final timestamp,
  the actual completion interrupt and submit completion; skipped draws must
  still all have reason `skipped_no_output_contract`.
- On this healthy capture: no recovery/resource-pressure drains, every executed
  draw queued, exactly one fence wait per batch, and fence waits no greater
  than dependency points. No wall-clock threshold or draw/key ratio is used.

### Command batching and ordering

`graphics/vulkan/src/batch.rs` retains private upload bytes, prepared draw state,
colour LOAD data and the initial D16 plane. At a dependency it records **one
primary command buffer** containing uploads, all draws, individual shader-status
captures, and colour/depth readback. There is **one queue submission and fence
wait** for a healthy interval. The D16 attachment stays resident between draws;
later depth tests consume earlier depth writes. Depth-only colour scratch stays
private and is never written over the guest's D16 storage.

The runtime drains before labels/EOP timestamps, shared-memory barriers, waits,
submit completion/flip eligibility, shader/index/texture feedback reads, attachment
changes or detected CPU target changes. Root and nested IB acquisition drain
only when a pending attachment write aliases the commands being fetched; an
unrelated IB boundary no longer forces a GPU wait. Root ownership and ordered
alias patches from rounds 3/8 are preserved. CPU target stores and publication
finish before the release scalar and LABEL/interrupt. No queued work from that
completed interval remains to write guest memory afterwards.

Shader status remains a correctness gate. All currently supported shader writes
are to private attachments or fault status; guest stores/atomics remain refused.
If any queued draw reports a fault/refusal, the speculative attachment result is
not published. The backend restores and replays **only the completed prefix**
from retained original LOAD/upload data. It also saves original GPU heap ranges
first overwritten after draw zero, excluding ranges already initialized by the
prefix uploads: later index/launch/resource uploads cannot corrupt replay inputs.
It then uses the existing synchronous path for the exceptional suffix, including
resident-feedback retry. No fault is skipped. CP state and summary checkpoints
restore the faulting draw's position; a queued shader fault outranks a later
host decode/admission failure. Fault captures retain the original draw's IB and
packet offset rather than attributing the shader failure to its later EOP.

Command buffers, depth/framebuffer owners, staging/status/readback allocations,
and referenced heaps survive confirmed completion. Replaced heap leases are
retired with the batch. Unconfirmed completion still immediately fail-stops with
retained ownership. A bounded pressure drain applies at 1024 pending draws or
more than 512 MiB of retained payload; it is counted separately and never invents
a completion. The private regression requires no such drain.

The implementation uses explicit transfer/shader/attachment/host memory barriers
as well as a fence. Khronos's
[synchronization specification](https://docs.vulkan.org/spec/latest/chapters/synchronization.html)
distinguishes execution completion from memory visibility; a fence alone does
not replace the device-to-host memory dependency before reading results.

### Incremental mirror and the live-memory limitation

`Backing` has optional exact revision, range-generation and dirty-journal hooks.
`PageImages` implements them for every insert/write/release write, with globally
unique versions and a bounded physical-range journal. A mirror retains its MAP
layout and physical-piece index. Unchanged revisions require no page reads;
otherwise only dirty physical pieces and their VA aliases are refreshed. Journal
overflow falls back to generations/fresh reads. MAP/ATTR/UNMAP and changed context
rebuild the page tables and exact partial-byte coverage. Reusing backing IDs in
a new replay cannot reuse the old page versions.

The CPU mirror itself is retained. Uploads use explicit changed ranges, with
four-byte transfer alignment and canonical neighbouring bytes; shader launch,
index and status data are recorded at their ordered draw positions. The old
full-mirror `Vec` comparison/upload copy and `Buffer::write_changes` path are gone.
Staging maps once for the interval's ranges. Colour and depth input checks use
exact backing revisions where available, avoiding repeated unchanged target reads.

**Live RAM does not claim a dirty generation it cannot prove.** `RamBacking`
still observes current shared memory through a fresh volatile scan, comparing
cache lines and updating only changed bytes without full-mirror allocation/copy.
Guest RAM replacement is revalidated through the current borrowed memory table.
Reliable live DIRTY notifications are still absent (the existing SPEC S10 open
choice); eliminating that scan requires a separately established tracking source.
The replay's generation fast path must not be presented as measured live dirty
tracking. No kernel or wire-protocol change is made here.

### Counters, validation and Metal commands

Each live submit prints `phase=draw_batch` in `opgpu-backend.log` with **deltas** for created pipelines,
hits, compile time, fence waits, command buffers, dependency points, pressure and
recovery drains, refreshed/uploaded mirror bytes, staging, recording, fence-wait
and readback microseconds. `distinct_keys` describes that submit. Periodic/stop
summaries retain cumulative `PhaseStats`, `MirrorStats` and cache statistics.
The first-draw `vk_draw_us` now measures preparation/recording; use `wait_us` on
the batch line for the actual fence wait. `sync_points` counts drains with work,
including attachment/feedback dependencies; empty labels do not inflate it.

**PASS here:** runtime **121** default tests, Vulkan **6**, vhost transport **27**,
and the private r10 CPU state audit. The audit sees 114 captured draw states,
including 42 no-output states, and confirms that depth-tested/depth-only draws
must be covered. New CPU tests check physical dirty aliases, permission rebuilds,
new backing generations, volatile live fragments and holes, exact key epochs,
and restoration of original bytes when later uploads overlap earlier inputs.

**OPEN on Metal:** this sandbox cannot create a Vulkan instance
(`ERROR_INCOMPATIBLE_DRIVER`). The new GPU tests compile but cannot execute here.
No new latency result or setup-page repair is claimed. The authored GPU tests
include one fence across blended draws, prefix/CP-state preservation with a valid
draw after a fault, and two depth draws where the second must consume the first's
D16 write. Existing EOP timestamp, feedback, killed-fragment/depth, partial MAP,
refusal/fault and pixel-oracle regressions exercise the batch path too.

Run all authored GPU regressions (including the two pipeline-cache tests):

```sh
OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture
```

Run the exact private replay; this command itself performs both cold-object and
same-device warm-object passes:

```sh
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture
```

For a shorter first GPU gate, run the same cargo invocation with filters
`setup_batched_depth_visibility_and_single_fence` and
`resident_draws_preserve_blend_refusal_fault_and_eop_boundaries` separately,
using `--ignored --exact --test-threads=1 --nocapture`.

After Metal passes, the next S24 measurement can reuse the r9 modules:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu

OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache \
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r15-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-setup-r15-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r15 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r15-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

Compare the actual execute RTTs, batch phase deltas, descriptor generations,
interrupt ordering, page text and black-frame count. In particular, distinguish
remaining live volatile scans from replay-memory hits before choosing the next
optimization. No Sony payloads or bytes are added to git; no console experiment,
S24 run, architecture/ADR change, commit, or bead closure is performed here.


## Round 14: cache graphics compilation at the draw boundary

2026-10-27, based on `abea577`. **MEASURED by the supervisor:** setup-page
submits take 2–54 seconds on the host in r5/r10/r11, compared with milliseconds
on retail. R11 submits 515/524/531/532/533 take approximately
44.7/44.1/24.3/38.4/16.6 seconds. This supplies the missing timing explanation
for the shared-ring producer running ahead of the compositor in round 13.

The private host profile `/private/tmp/t5-setup-r10-s24/prof-564.txt` samples
**18339 of 19335** test-thread stacks inside `vkCreateGraphicsPipelines` through
`Vk::draw_resident` (94.85%). The children include SPIRV-Cross conversion and
MoltenVK's fragment-library/Metal compiler path. The old implementation created
a pipeline layout, two shader modules and a graphics pipeline on **every draw**,
then destroyed all four. GCN-to-SPIR-V translation also ran every draw.
The repeated compilation is established; whether eliminating it alone restores
correct setup-page scheduling and pixels remains **OPEN** until the next S24.
The asynchronous ioctl proposal in round 13 is deferred pending that measurement.

### Implementation and correctness contract

- `graphics/vulkan/src/pipeline.rs` owns shader modules, graphics pipelines,
  the shared 96-byte push layout and a `VkPipelineCache` for the device lifetime.
  Shader lookup hashes the complete SPIR-V words and compares them for equality;
  collisions cannot substitute another shader. Pipelines use both module
  identities and the actual static create-info values: vertex bindings and
  attributes, input assembly, viewport/scissor counts, raster state, multisample
  state and masks, blend attachments, depth/stencil state, and the dynamic-state
  set. The render-pass compatibility signature includes BGRA8 and optional D16.
  The invariant single subpass, sample count, `main` entries, layout, absent
  extensions/specialization/tessellation and zero pipeline flags are documented
  beside the key. Future changes to those invariants must extend the recipe.
- Viewport (including depth range), scissor, blend constants, stencil reference
  and depth bias use core Vulkan 1.0 dynamic commands, recorded on **every draw**.
  Currently admitted constants/reference/bias remain zero; unsupported guest
  modes retain their existing refusals. Extents, framebuffer/render-pass handles,
  runtime push values, draw counts and target contents do not specialize a
  compatible pipeline. No extended-dynamic-state device feature is needed.
- `draw_cache.rs` hashes equality-checked decoded reachable code and offsets,
  all fetched subroutine code and entry addresses, and the ABI's complete
  specialization inputs: stage/code VA, launch allocation and mode, shader I/O,
  colour export format, clip convention, early-depth setting, image/sampler
  catalogues, and NaN option. Programs/descriptor catalogues are still read and
  admitted through the current MAPs every draw. Runtime user SGPR data remains
  a push-pointer load; resolved fetch targets and image catalogues have explicit
  key inputs. Cached SPIR-V cannot conceal changed code or descriptors.
- The register-array fallback transformation is cached too. An identical
  `ERROR_INITIALIZATION_FAILED` pipeline compiler rejection reuses the same
  error and reaches the existing fallback without another native compilation.
  Other driver failures are not retained. No draw or guest fault is skipped.
- `draw phases` includes cumulative `PipelineStats` and `TranslationStats`.
  Periodic and stopped summaries also print them as `opgpu: draw cache`.
  `pipelines_created` counts successful Vulkan pipeline objects; `pipeline_hits`
  counts reuse, `pipeline_failures`/`cached_failures` distinguish compiler rejects,
  and `compile_us` includes actual pipeline-creation time, including failed
  attempts. Translation counts/time and shader-module counts/hits are separate.
  The disk cache's `persistent_bytes_loaded` measures compatible bytes supplied
  to the driver; it does not claim a driver-reported binary-cache hit or timing.
- Completion, writeback, labels/interrupts, IB acquisition and ioctl scheduling
  retain their existing ordering. This is the shader-cache implementation already
  described by chapter 09's submit path, inside the existing renderer/runtime.
  No kernel, protocol, architecture or ADR change is needed.

The relevant primary contract is Khronos's
[pipeline and pipeline-cache specification](https://docs.vulkan.org/spec/latest/chapters/pipelines.html):
compatible render passes permit pipeline reuse; dynamic values are supplied by
commands; driver cache blobs can be retrieved and supplied on a later run.
The version-one blob header identifies vendor, device and `pipelineCacheUUID`.

### Optional persistent host cache

Set **`OPGPU_PIPELINE_CACHE_DIR`** to an absolute directory outside every Git
repository, for example `/private/tmp/t5-opgpu-pipeline-cache`. Persistence is
otherwise disabled; the in-memory caches always operate. Canonical parent
checks reject repository directories, including symlinked ones. Driver blobs
may contain shader material and must remain private, outside git.

File names include **driver UUID, pipeline-cache UUID, vendor/device IDs and
driver version**. An incompatible/truncated header starts an empty cache; driver
rejection retries creation with empty data. Writes use unique sibling temporary
files and atomic rename. Save happens on backend stop, normal device destruction,
or an explicit `save_pipeline_cache()` call (including the private replay).
Concurrent runtimes can replace compatible snapshots; losing one runtime's cache
entries changes performance only. Unconfirmed GPU completion still fail-stops
without teardown or persistence. As Vulkan specifies, warm-start speed remains
a driver property; measure it rather than infer it from loading a file.

### Validation and exact Metal commands

CPU/default validation: Vulkan **5 tests pass**, runtime **120 tests pass**
(37 library, 5 display, 45 draw/CPU, 33 execution). These include actual mocked
Vulkan cache lookups/handle identity and compiler-rejection reuse, separation
for every static key field, dynamic-value exclusion, header/path validation,
translation reuse/code/launch/subroutine invalidation, spill reuse, and ABI/I/O/
image/sampler specialization separation. No private bytes are added to git.

**OPEN on Metal:** this sandbox returns `create instance:
ERROR_INCOMPATIBLE_DRIVER` on the new synthetic GPU test, before any draw.
The following ignored tests compile here but require the supervisor's GPU run:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_pipeline_cache_reuses_dynamic_state_and_separates_fixed_state \
  -- --ignored --exact --test-threads=1 --nocapture

OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_pipeline_cache_persists_and_loads_driver_data \
  -- --ignored --exact --test-threads=1 --nocapture

OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
  OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache RUSTC_WRAPPER= \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture

RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --skip setup_pipeline_cache_persists_and_loads_driver_data \
  --test-threads=1 --nocapture
```

The synthetic cache draw sequence expects three pipelines for eight draws,
including scissor/viewport changes and separate write-mask/culling states,
with identical restored pixels and EOP. The persistent test saves an actual
driver cache and verifies a second device loads a compatible blob. The private
r10 test retains the real submit-564 **no-fault**, 81-label, stored timestamp,
and completion-interrupt checks, and allows only the named no-output refusals.
It requires **pipeline creations < one quarter of executed draws**, >75% pipeline
hits, and >75% translation hits. Run that same command again to compare warm
`compile_us` and wall time; pipeline object counts themselves remain per device.

For the next live measurement (no kernel changes; the r9 modules are reusable):

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu

OPGPU_PIPELINE_CACHE_DIR=/private/tmp/t5-opgpu-pipeline-cache \
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r14-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-setup-r14-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r14 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r14-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

Compare per-submit execute RTT and cache summaries against r11, check whether
same-address descriptor generations remain current at ioctl entry, and inspect
page text and black-frame counts. A cache improvement by itself is not proof
that the independent rendering/interleaved-text issue is solved.


## Round 13: separate producer, shared command ring, and asynchronous admission

2026-10-27, based on `0a93800`, after the owner committed round 12.
**Established:** the submitter is GnmCompositor and the failing IB lies in
ShellUI's shared client arena. **Not established:** the exact writing thread,
reuse signal, or that changing ioctl return alone prevents this failure.
No production execution, kernel or protocol change was made. The asynchronous
admission design below is a proposal for the supervisor, with its architectural
and timing requirements explicit.

### Identities and shared storage

**MEASURED, r11:** every one of the **3540** `gc-descriptors` records belongs
to **GnmCompositor PID 1430 / TID 100132**, including the failed submit 534,
ioctl sequence **288890806984**. ShellUI is **PID 1436, `eboot.bin`**; its
observed compositor socket requests run on **TID 100122**, named
`SceShellUIMain` in the later process inventory. The server's socket handler
is **PID 1430 / TID 100233**. These are three distinct roles, not evidence
that the ioctl thread authored the commands.

At **26917 ms**, ShellUI sends the command-0 initialization envelope/body on
Unix-stream connection **222**. The reply header arrives at **26970 ms** and
the 4280-byte payload at **26971 ms**. The captured first 64 payload bytes
match in the server write and client read. Their typed fields identify system
arena base **`0x1000000000`**, video arena base **`0x1080000000`**, and **seven
2-MiB system chunks**. Thus `0x1000000500` is inside this client's system
arena, not an arbitrary compositor-local scratch address. The whole reply's
token list is outside that bounded capture.

**READ, userspace only:** the established sharing path in
[the dmem note](t2-dmem-sharing.md#evidence-and-terminology) maps the allocator's
direct tokens into the server and sends the same tokens/bases to the client.
`libSceComposite` initializes and maps those arenas at module offsets
`0x3273–0x3307`, using the checked batch-map helpers at `0x4800`/`0x48c0`.
The client fills mapped system chunks with its allocator's debug fill before
using them. The server allocator constructs the base from the client slot
at GnmCompositor `0x110–0x16a`. These observations plus the successful startup
support **shared server/client access by 1430 and 1436**. The server's GPU
MAP and IB reads positively confirm its current access to the physical pages.
R11 has no successful mmap/batch-map argument journal or VM-map snapshot that
independently identifies every client alias, its physical token, or the TID
performing each mapping. Do not turn the startup IPC caller TID into a measured
CPU-store or mmap TID. Another process's coincidentally equal VA is insufficient.

**READ:** `sceCompositorSetGnmContextCommand` (`libSceComposite +0x400`) stores
DCB pointer/size and CCB pointer/size in a shared parameter record, then puts
an offset-tagged command in a **256-entry shared ring**. It does not issue a
GC submit or copy the DCB body. `sceCompositorFlush` (`+0xb10`) publishes the
ring with an sfence and a shared stall/release word. GnmCompositor's consumer
(`+0x5990`, notably `+0x5a34–0x5b2f` and `+0x6282–0x6368`) reads those
records, validates their arena extents, appends their pointer/size pairs to
its submission list, and advances shared consumer positions. This is a real
producer-to-submitter interval **before** the kernel sees the GC ioctl.
The ioctl-entry snapshot cannot protect that earlier interval.

### Ordered observations around the fault

Latest same-address entries, all PID/TID **1430/100132**. Entry metadata is
the bounded first-16-root observation; e.g. a root beyond index 15 is not
claimed absent.

| Runtime submit | Ioctl entry ms | Roots at `0x1000000500` (index:dwords) | Execute RTT us | GRAPHICS delivered ms |
| ---: | ---: | --- | ---: | ---: |
| 525 | 159539 | 5:670, 11:670 | 11306886 | 170862 |
| 527 | 173233 | 5:670 | 923771 | 174160 |
| 529 | 174204 | 5:548 | 304534 | 174511 |
| 532 | 198844 | 5:670, 11:1330 | 38415834 | 237261 |
| 533 | 237277 | 8:1330 | 16606440 | 253885 |
| 534 | 253897 | 5:1330, 11:670 | 6430776, fault | withheld |

For 532, flip entry is **198821 ms**, ordinary flip return **198842**,
GC entry **198844**, execution/retirement **237261**, GRAPHICS **237261**.
Then 533's ordinary flip enters **237262**, returns **237275**, GC entry is
**237277**, retirement **253884**, GRAPHICS **253885**. Then 534's ordinary
flip enters **253885**, returns **253895**, GC entry is **253897**, and it
faults at **260328**. Reset actions follow at **262334–262335**. These flips
are all compositor port **2**, alternating indices **0,1,0**, with **EOP=0**
and no submit-associated token. `gpu-flip` return is not itself a timestamp
of a delivered display kevent. The current ordinary-flip implementation waits
for matching runtime FLIP_DONE before returning, so these are completed
ordinary flips, not a fabricated GC completion for 534.

The earlier note's self-timestamp table remains valid: 533 writes in-buffer
offsets 32 and 5288; 534 writes 32 and 2648 before failing. Their values do
not timestamp CPU reuse or identify its ownership signal. No retained runtime
scalar write explains the replaced EOP/NOP headers. Kernel `gc_event` only
routes selector-2 interrupts and does not re-store their labels.

**Additional measured candidate for an already-satisfied wait:** the dependency
snapshots also contain repeated eight-byte EOP immediate-zero stores to
**`0x1000200b00` and `0x1000200b08`**, all with data selector 2 / interrupt
selector 0. In 532, roots **4,7,10** clear **b08,b00,b08** respectively; both
words are initially 1. In 533, roots **4,7,10** clear **b00,b08,b00**; the
initial b00 value is 1, but **b08 is already 0 before execution starts**.
These are different from the unique per-frame words at 0830/0838/0840 and
0848/0850/0858, each initially 1 and then cleared once. Repeated clearing of
the same word can matter if the CPU rearms/reuses it between stores. This
does **not** establish that either word owns the DCB rather than another
resource, that the writer polls it, or that a particular CPU rearm occurred.
That association and the intervening stores must be observed, not guessed.
The shared CPU/GPU regression now checks the captured initial b08 values and
the exact repeated-clear sequence as well as terminal interrupt ordering.

**MEASURED observation limits:** the socket observer reports **45 completed
operations / 944 captured bytes**, zero pending observed operations, and no
reported errors/drops. Its configured budgets are not exhausted. ShellUI's
observed calls are startup connection 222 and a later exchange on connection
230 (**36163–36169 ms**). No socket operation is recorded from **38112** to
**643136 ms**, including the entire 532–534 interval. This agrees with the
shared-ring path; it supplies no per-frame socket-message ordering or enqueue
time for the old long descriptor. It does not exclude another transport.

R11's `kevents.txt` contains **registrations** plus **3538 deliveries of
GRAPHICS -14/0x41**, all to compositor TID 100132. The observer's delivery
predicate in `gpu_ipc_trace.GPU` explicitly selects only that filter/ident.
Consequently **vblank/flip kevent delivery times are unobserved**, not absent.
The compositor registers vblank and other display events; ShellUI registers
display events too. `dce_vblank` posts independent timer events, while
`dce_event` posts matched FLIP_DONE events. Vblank is not GPU-work completion.
None of these drivers directly posts the client's rendering event flag.

No `sceGnmSubmitDone` ioctls **0xc0048116/0xc004811d** occur in the observed
GC request inventory. Protocol SUBMIT_COMPLETE is not that userspace API.
The repeated **0xc0088101** prepare operation preserves input and produces no
label or event in our implementation; its successful return is not a simulated
GPU completion. The virtual-client query **0xc0048113** occurs only in the
post-fault reset at **262335 ms**, so its synthetic client value does not explain
a pre-534 ownership release. None of this excludes a direct shared-memory poll.

### Reuse signal and whether asynchronous ioctl return suffices

**READ:** the client has at least three different synchronization mechanisms:
ring capacity/parameter-consumption positions (`sceCompositorReserveCommandBuffer`
at `+0xde0`, allocation helper `+0x2450`), local shared stall words, and
`sceCompositorWaitEndOfRendering` (`+0x25f0`). The latter waits without a timeout
on a per-client bit of **`SceCompositorEventflag`**, with consuming wait mode
`0x21`; it does not poll a GC interrupt or an in-IB timestamp. R11 records
ShellUI opening that flag as handle **383** at **34765 ms**, and
`SceCompositorMultiEVF_0` as **384** at **34766 ms**. The exact calling path
used before reusing this DCB is **OPEN**: a buffer allocator can also poll
its own GPU fence. Ring parameter storage becoming reusable does not by
itself prove that the DCB it references is no longer pending on the GPU.

The strongest identified API-level candidate is the client's rendering flag
or shared-ring consumption, not a per-frame socket reply. The generic failure
trace cannot resolve successful waits/sets or CPU loads. R11's locked EVF
observer selected other names, so it does not contain transitions for either
compositor flag. Do not identify unrelated repeated ShellUI EVF timeouts as
this wait merely from their timing or handle shape. No measured early/faked
rendering flag or wait-on-label satisfaction has been found.

**Important countercheck, READ:** GnmCompositor's rendering loop calls its
submit-list dispatcher at module **`+0x790e`**, through `+0xec60 -> +0xbb90`.
After timing/accounting, it explicitly calls the GRAPHICS wait at
**`+0x7985 -> +0xec70 -> +0xa6c0`**. That wait has a **2,000,000-us** timeout.
No next-frame command collection occurs between those two calls. The dispatcher
can issue several ioctl batches on some paths; r11 does not establish an
additional delayed batch inside those particular calls. For the observed
532–534 sequence, delivery-to-next-entry gaps are about **16 ms** and **12 ms**,
not another tens-of-seconds kernel wait after the prior interrupt.

Therefore the very long execution blocks **do stall the submitter**, and can
expose producer/consumer lifetime assumptions in the shared ring. But **an
early ioctl return alone is not an established root fix**: this loop would
then wait for the same actual GRAPHICS completion in userspace. It also starts
its two-second watchdog earlier. With actual completion taking 38.4 or 16.6 s,
asynchronous return can expose a timeout even on valid input. Moving the wait
cannot make host work finish sooner, recover pre-entry overwritten bytes,
or justify early fences, delayed vblank, suppressed errors or fabricated events.
The owner's statement that retail submit returns immediately is the intended
admission contract; no new retail timing measurement is claimed here.

### Proposal for the supervisor: separate admission from retirement

**Architecture evaluation:** asynchronous admission is compatible in principle
with chapter 09's single runtime, MAP-only reads, opaque kernel descriptors,
and faithful completion. It is not a drop-in removal of the existing wait.
The chapter's 2026-10-25 amendment selects **one active graphics submit per
context** as the initial assumption. Current v1 has **no SUBMIT admission ACK**;
the used descriptor does not prove owned IB bytes. `gc_target` and
`opgpu_transfer` are syscall-stack objects, `sc->active` identifies one callback,
the aspace `gpu_busy` gate protects exports until retirement, and the 64-result
dedup window assumes the current request lifecycle. A supervisor-reviewed
amendment/contract decision must distinguish queued/admitted from active and
retired work. A kernel taskqueue that merely retains opaque descriptors and
returns before the runtime acquires their bytes does **not** solve ownership.
Copying or parsing DCB bytes in the kernel conflicts with chapter 09 and is
not proposed.

Concrete proposed lifecycle, **ASSUMED until implemented and verified**:

1. Validate/snapshot opaque descriptors, allocate a durable request with
   context/image/epoch/submit identity and owned process/event/DCE references,
   reserve bounded admission and memory capacity, and pin the confirmed MAP
   generation. Do not retain a syscall-stack callback or use worker `curproc`.
2. The same runtime acquires exact root IB bytes through those MAPs with an
   acquire boundary. A bounded admission service must remain responsive while
   the executor waits on Vulkan. The current `CommandBacking::new` ownership
   is inside execution, not a pre-execution queue admission service.
3. Add a negotiated admission acknowledgement to the **same** protocol,
   separately identified from LABEL/SUBMIT_COMPLETE/ERROR. Return ioctl success
   only after ownership is acknowledged; no completion memory/event is made
   visible by admission. A used-ring entry, diagnostic capture, elapsed timer
   or queued descriptor is not this ACK. Pre-admission failure remains an
   ioctl error. Duplicate requests acknowledge the same admission, never enqueue
   or execute twice; pending/terminal result history cannot evict live requests.
4. Execute FIFO per context, retaining one executing submit if that remains
   the selected policy. Preserve ordered GPU writes into pending command
   snapshots, including physical aliases **across submits**, as today's wrapper
   does within a submit. Resource reads and nested-IB fetches retain their
   specified ordered semantics; root ownership is not permission to prefetch
   arbitrary future resource generations. Bound queue bytes, requests, labels
   and backpressure explicitly; never drop an admitted submit.
5. After actual GPU work and target writeback, publish atomic labels and route
   their original interrupts. Retire the matching request on real completion
   or execution error, with exact DCE-token handling. Replace `sc->active`
   routing with durable context/request ownership; LABEL currently lacks a
   submit id, so either specified per-context FIFO routing or a negotiated
   wire change is required. No event can target a new image/PID after exec.
6. Revoke/ATTR/UNMAP/context destroy/exec/exit/transport reset must stop new
   admission and drain or cancel every affected request under a proved lifetime
   rule before releasing pages/image references. An unconfirmed request retains
   pins and quarantines under the existing fail-closed policy. Display memory
   readers participate in the same drain. Admission ACK never authorizes VM reuse.

Required acceptance checks are delayed-executor admission/return with no early
label/interrupt; two independent producers and a shared DCB ring; bounded
queue backpressure; ordered alias writes into a queued next submit; duplicate
pending/retired requests and sequence wrap; faults/partial labels/flip cancellation;
and close/exec/exit/revoke/reset races with no stale callbacks or early unpin.
The live check must also measure completion against the compositor's two-second
watchdog. A faster return with an earlier timeout is not success. Existing
offline replays alone cannot validate these syscall/lifetime properties.

**Decision for this turn:** record this proposal rather than change production
ordering on an unproven causal premise or partially replace its lifetime
contract. Workers did not edit chapter 09 or an ADR. The next decisive evidence
is ShellUI `SetGnmContextCommand`/Flush publication (DCB VA/size, PID/TID,
shared indices), actual DCB reuse, server descriptor collection, and the
client rendering-flag/label wait, all before the GC ioctl. Observe the named
userspace exports without changing their bytes or consuming queue entries.
Successful mmap/batch-map metadata should establish the shared backing aliases;
bounded display-delivery observations should distinguish vblank from flip done.
Include CPU reads/rearms of b00/b08 and the unique per-frame completion words
when identifying the actual DCB reclamation predicate.

### Reproduction and prepared observation

The private Python regression now independently correlates both sides of the
startup arena reply, producer/submitter identities, previous entries, flip
returns, GRAPHICS deliveries and the absence of recorded per-frame socket
operations. It prints no private bytes. Run it with:

```bash
OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
python3 -m unittest discover -s tests/orbis -p test_setup_r11_evidence.py
```

Validation: both private Python checks, the 11 capture checks and four EVF
observer checks **PASS**; private 532 -> 533 -> faulting-534-root CPU replay
with the additional initial-value/repeated-clear checks **PASS**; default
runtime release suite **118 passed**. The changed GPU helper compiles; its
ignored Metal replay was not rerun here. Formatting and `git diff --check`
pass. No commit/push, bead closure, protected-path edit or Sony bytes were
added. The attempted bead note update failed opening the external Dolt `LOCK`
(`operation not permitted`), so the supervisor must record that tracking note.

The existing round-12 CPU/Metal replay commands remain applicable. Prepared
S24 below adds the already-supported **locked EVF observations**, with every
set/clear (including unchanged sets). It reuses the unchanged modules/backend;
it does **not** yet supply the additional userspace ring/store or display
delivery probes and is not a claimed fix build. No S24 or console run was made.

```bash
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r13-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r13-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r13 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r13-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails \
  --evf-name SceBootStatusFlags --evf-name SceCompositorEventflag \
  --evf-name SceCompositorMultiEVF_0 --evf-all-ops
```

## Round 12: r11 submit 534 has conflicting command generations at entry

2026-10-27, `t5/ib-nop-tail` at `06caed7`. The supervisor reports the budget
fix and all existing GPU tests passing on Metal. **Investigation remains OPEN;
no new execution fix is established.** The new evidence does not reproduce a
late completion store overwriting the faulting header. Changing packet lengths,
deferring every label, or substituting an older generation would conceal an
already inconsistent submitted stream. No such workaround was implemented.

Source: `/private/tmp/t5-setup-r11-s24/runs/setup-r11/`, including the entry and
admission tails in `gpu-captures.json`, `trace.txt`, `opgpu-backend.log`, and
`opgpu-ibs/{ib-faults,ib-write-provenance,fault-00-generations}.jsonl` plus their
private binary files. Frames remain in `/private/tmp/t5-setup-r11-s24/frames`.
The owner reports black from frame 36 and one Hp3d timeout/reset. No console or
new S24 run was started here.

### What changed at the 670-dword boundary

**MEASURED:** root 5 of submit 534 advertises **1330 dwords** at
`0x1000000500`; root 11 advertises **670 dwords at the same VA**. The current
memory contains the **short generation's complete EOP at dwords 664–669**.
Its final high data dword is zero. In the earlier long generation, dword 669
was an ordinary NOP header whose one-word payload was at dword 670. The short
EOP's high data word therefore replaces that header. The original payload at
dword 670 survives and is now reached as a reserved Type-1 header. The fault
is at byte **2680**, after a complete EOP, rather than at a truncated NOP.

The value supplied in the fault report is a repeated NOP payload in the
previous generation (54 occurrences there, 52 in the faulted generation).
Its occurrence at dword 670 is unchanged from submit 533. It is not a new
timestamp/header generated by the executor. READ in the existing private
11.00 **userspace** GnmCompositor analysis: the emitter at module offset
`0x16e60` writes this ordinary NOP/payload pair before SET_SH_REG, at
`0x16eba–0x16ecb`. Its EOP emitter at `0x18250` writes a six-dword packet and
advances its cursor by six dwords. These identify packet construction, not the
dynamic caller that replaced this particular tail. No retail kernel was read;
no instruction listing or Sony bytes are included here.

**Entry/admission correlation:** ioctl sequence **288890806984**, PID 1430,
TID 100132, guest time **253897 ms**, has both root sizes above. Its complete
`gc_entry_tail` and `gc_tail` for short root 11 agree exactly with bytes
2616..2679 of the host admission. Both show zero at dwords **668 and 669** and
the short EOP header at dword 664. Long root 5's entry/admission tails also
agree with its host tail, including submit 533's earlier end timestamp. The
entry descriptor-table hex dump itself is incomplete; the two separately
captured entry-tail descriptor metadata records are complete. Do not describe
that missing table payload as a validated full raw descriptor array.

Neither 64-byte tail captures long root 5's internal dwords **670–672**. The
host admission and consumed snapshots show those words unchanged from the
previous long generation. The entire 5320-byte admission equals consumption
(FNV-1a64 **411ec420f68a9806**); no 534-time execution mutation explains the
fault. The physical fragment boundary is byte **2816**, after the fault.

### Stores, interrupts and the causality limit

**MEASURED scalar provenance:** 60 retained writes intersect this IB, from
submits 333..534. Their relative destinations are only **32** (30 writes),
**816** (1), **2160** (17), **2648** (10), and **5288** (2), all eight-byte
scalars. None overlaps the changed packet headers at dwords 653, 659, 664 or
669. Neither half of any recorded value equals the faulting payload.

Relevant self-timestamp EOPs, all with interrupt selector zero:

| Submit | Packet relative to IB | Destination relative to IB | Recorded value |
| ---: | ---: | ---: | ---: |
| 532, short root 5 | 40 | 32 | 6487402880 |
| 532, long root 11 | 40 | 32 | 7164023650 |
| 532, long root 11 | 5296 | 5288 | 7352752822 |
| 533, long root 8 | 40 | 32 | 7581556612 |
| 533, long root 8 | 5296 | 5288 | 7687178300 |
| 534, faulting root 5 | 40 | 32 | 7913432849 |
| 534, faulting root 5 | 2656 | 2648 | 7975470868 |

The first short descriptor in 532 actually acquired a long-generation prefix
ending in the terminal NOP, hence it did not execute the short EOP at 2656.
The 534 store at 2648 is in its reserved NOP body at dwords 662–663. It cannot
write the high EOP data word at dword 669 or its surviving payload at 670.
The 533 end timestamp at 5288 is still present in 534's long tail; its
presence is consistent with an unchanged reserved timestamp slot.

| Guest ms | Trace action |
| ---: | --- |
| 198844–198845 | 532 entry, admission and export |
| 237261 | 532 execution completes after 38,415,834 us; GRAPHICS `0x41` delivered |
| 237277–237278 | 533 entry, admission and transport |
| 253884–253885 | 533 execution completes after 16,606,440 us; GRAPHICS `0x41` delivered |
| 253897 | 534 entry already has the conflicting long/short generations |
| 260328 | 534 faults after 6,430,776 us; no terminal interrupt |
| 262334–262335 | Exception/client reset ioctls |
| 262354 | 535 entry after reset |

The synthetic timestamp clock and guest DTrace clock have different origins
and run independently. The trace brackets the requests; it does not timestamp
each store or each CPU instruction. Do not equate timestamp tick values with
guest milliseconds or invent a per-store wall-time correlation.

**READ existing ordering:** EOP flushes completed Vulkan work and target
writeback before sampling its timestamp and publishing the aligned scalar.
The live sink buffers events until command execution returns; kernel `gc_event`
does not store labels again. In 532/533 the single interrupt EOP is the last
root (14), writing `0xff8000608`. All other stores precede it. No later PM4
work exists in those submits to flush after that interrupt. The new replay
also checks backing writes, including GPU writeback, cannot occur after that
event. Static target resolution through the captured physical MAPs finds no
colour-target overlap with **any** command root in these two submits. This
does not identify every possible earlier CPU writer.

The existing root acquisition occurs after SUBMIT dispatch and before any
runtime label can release command storage. Moving it earlier within 534
cannot restore a header already replaced at ioctl entry. Likewise, 533's
terminal interrupt precedes 534's entry by about 12 ms: 534 was not sitting
behind an unfinished 533. No ordering violation in that path is demonstrated.
Globally moving mid-stream labels to submit end is not justified: labels are
ordered dependencies of the PM4 prefix, and can precede later packet work.

**OPEN root cause:** identify the CPU emitter/caller and ownership signal
that installs the short EOP while a longer descriptor remains in the same
batch. Long host executions could expose an earlier ownership/timing error,
but this is a hypothesis, not proof of a store after an interrupt. Existing
trace does not contain CPU store watches or a complete 534 dependency dump.
The next decisive observation is the command-builder cursor/short-tail
replacement and descriptor collection, with producer identity, before ioctl
entry, correlated with completion stores. Repeating the same tail observer
alone cannot supply that missing writer identity. No defensible root fix can
be inferred from the current captures alone.

### Regression and exact commands

New private CPU regression replays complete captured submits **532 -> 533**
on the same executor, installing each later captured CPU memory snapshot
between submits and verifying identical MAPs. It then installs and executes
**only 534's exact faulting root**; it does not invent the uncaptured preceding
roots. Both predecessors must complete with their real terminal interrupts;
the damaged root must still report Type1 at byte 2680 with two prefix labels
and no completion/interrupt. A backing wrapper rejects any store after each
terminal interrupt. The GPU variant exercises actual target writeback and
requires all skips to be `skipped_no_output_contract`, by refusal counters.
The Python correlation independently verifies both entry/admission tails and
the non-overlapping retained scalar provenance, without printing private bytes.

Validation: default runtime release suite **118 passed**; the new private CPU
sequence **PASS**; private Python correlation **PASS**; the 11 existing capture
parser/observer checks **PASS**. The GPU regression builds and stops at the
known Vulkan `ERROR_INCOMPATIBLE_DRIVER` instance-creation error in this sandbox.
No new Metal or live-run success is claimed. Changed Rust formatting and
`git diff --check` pass.

```bash
OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
python3 -m unittest discover -s tests/orbis -p test_setup_r11_evidence.py
OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r11_ -- --ignored --nocapture

# Working Metal session; this sandbox still fails Vulkan instance creation.
OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r11_gpu_ -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --test-threads=1 --nocapture

# Prepared rerun only. Execution is unchanged; this is not a claimed fix build.
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r12-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r12-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r12 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r12-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

No runtime/kernel/protocol change, Sony material in git, architecture/ADR edit,
console probe, commit, merge, push or bead closure. Beads remains unavailable
because its external Dolt `LOCK` cannot be opened in this worktree's sandbox.

## Round 11 implementation record

2026-10-27, round 11 on `t5/ib-nop-tail`, based on `7fd95da` after the
supervisor rebased the NOP work onto main `281f637` (`t5/setup-page`).
The supervisor reports the r9 terminal-NOP replay passing on Metal.

**Round-11 status:** fixed the live work/event-budget conflation that falsely
faulted submit 564. Submit 565 is a reset-following request with timestamp
corruption already present at admission; the corrupted historical input remains
rejected. Its precise producer publication window and disappearance in a fresh
run remain OPEN. No kernel change; the round-9 modules remain reusable.

## Round 11: submit 564 is a legitimate stream, not a loop

Source: `/private/tmp/t5-setup-r10-s24/runs/setup-r10/`, especially
`opgpu-ibs/draw-textures-05.opgpdump`, `captures.jsonl`, `gpu-captures.json`,
`opgpu-backend.log`, `trace.txt`, `deci.txt`; frames in
`/private/tmp/t5-setup-r10-s24/frames`. This run did not enable the ioctl-entry /
CPU admission-tail observer. The owner reports frame 42 as the last page and
368 of 397 retained frames black, with two Hp3d timeouts/reset sequences.

**MEASURED:** submit **564** has **24 roots / 16,493 dwords**. There are no
INDIRECT_BUFFER/INDIRECT_BUFFER_CONST packets in those acquired roots, no
truncated packets, and no call/chain to decode. `0xff8000000` is a real mapped
**256-dword state IB**, submitted twice as roots **1 and 22**: context/clear
state, synchronization, register programming and complete NOP padding. Labels
elsewhere in that allocation do not turn this particular 1024-byte region into
a label-only buffer. The terminal-NOP rule did not redirect control here.

**ROOT CAUSE — READ source and reproduced:** `Runtime::default()` allows
`1 << 22` = **4,194,304 dwords**, but `Session::new` and transport reset
replaced that work limit with `MAX_EVENTS - 1` = **16,383 dwords**. The reason
was a conservative bound of at most one LABEL per dword, plus completion/Error,
within a **16,384-event** result/history capacity. The live transport therefore
used a different execution budget from offline/default GPU replays.

After root 21, **16,231 dwords** have been charged. Acquiring the ordinary
root-22 state IB adds 256, making **16,487 > 16,383**, so the old `load` reports
"possible loop" at that IB's VA before executing it. The last six-dword root,
**23**, contains the actual completion EOP at `0xff2ff8130`, writing
`0xff8000608` with selector 2. That packet is withheld by the false budget
fault. The complete submit produces only **81 LABEL events**: it never needed
16K output frames. No extent extension or packet skipping is involved.

**IMPLEMENTED:** keep the ordinary 4M-dword work budget and add a distinct
`Limits.max_labels`. Live sessions allow 16,383 labels plus one completion or
Error, preserving the existing bounded result cache and event sequences.
The executor checks the label slot **before the guest store**, so no completion
store can occur without its event. On exhaustion it preserves the completed
prefix and rejects the next label with `BadPacket`; it does not drop events or
invent completion. State/NOP dwords spend work, not event slots. Reset restores
both limits. Work-budget diagnostics now show charged/next/limit/depth instead
of asserting that an over-budget stream is a loop. Actual loops remain bounded.
[The protocol note](../../graphics/protocol/SPEC.md#runtime-resource-limits)
records these host limits separately from the hardware packet contract.

## Round 11: submit 565 already contains the old timestamp at admission

**MEASURED, trace chronology (guest milliseconds):**

| Time | Action |
| ---: | --- |
| 198967 | Submit 563 completes; GRAPHICS ident `0x41` delivered |
| 198972 | Submit 564 export/transport starts |
| 241468 | Submit 564 retires with the budget Error, after 42,495,183 us |
| 243474–243477 | Reset ioctls, GC reopen, SubmitDone recreation and GRAPHICS re-registration |
| 243483 | Submit 565 export/transport starts |
| 268057 | Submit 565 retires with the register-1 Error, after 24,573,834 us |
| 270063–270065 | Second reset/reopen/re-registration |
| 270079 | Submit 566 export starts |
| 270203 | Submit 566 executes successfully; GRAPHICS resumes |

`deci.txt` has the two corresponding Hp3d timeout/reset messages in order, but
no timestamps of its own. The reset times above are correlated syscall actions.
Submit 565 is **not queued behind 564 when 564 faults**: it starts after the
first two-second wait and reset. It is the first submit after the GC reopen
(the syscall observer's per-open count restarts at 1; the persistent runtime
submit id remains 565). The false fault causes the first withheld interrupt
and reset path; the second error occurs in that reset-following request.

**MEASURED, exact provenance:** `fault-00-admission.bin` is the **1576-dword**
root **14**, at `0x1000000500`, also saved as generation 009. At byte **5288**
it contains the eight-byte value **7,432,958,344**, exactly matching the recorded
**submit-564** EOP store from packet VA **`0x10000019b0`** (base + 5296) to
**`0x10000019a8`** (base + 5288). Its high dword is **1**, parsed at byte
**5292 / dword 1323** as a Type-0 register-1 header. That register lies outside
the supported register windows. This is the old 1330-dword generation's
in-buffer timestamp landing in storage occupied by the newer generation.

The admission and consumed copies agree everywhere except bytes 32..35,
where submit 565's own early timestamp changes the NOP payload. In particular,
the bytes causing the register-1 failure are **already present at admission**;
no CPU overwrite while executing 565 is needed to reproduce the error. The
later reread has a complete ordinary NOP at 5288 and valid register packets
thereafter, along with other changed relocation/data fields. That is evidence
of subsequent CPU changes, not authority to retry or replace admitted PM4.
The register windows and truncated non-NOP rejection remain unchanged.

**Causality boundary:** this is a follow-on malformed submission after the
564-induced timeout/reset, carrying a proven store from 564. It is not an
independent indirect-buffer routing defect or a 565 read delayed in a queue
behind 564. The available observations do **not** establish whether the old
EOP hit a partially prepared newer generation, whether reset published a
buffer retaining an old timestamp, or the precise producer's ownership rule.
Both the raw ioctl-entry table and a contemporaneous CPU view are absent.
The private malformed snapshot must still fail after fixing the budget; fixing
the initiating false fault removes its first timeout/reset trigger without
rewriting the historical 565 snapshot. A fresh live run must verify that the
reset-following corruption disappears; if it recurs, it needs its own producer
publication investigation, not a decoder exception or guessed fence/IB repair.

Next S24 enables `--opgpu-capture-admission-tails` again to compare raw entry
sizes and admitted CPU tails with host acquisitions. Its 64-byte tail cannot
show offset 5292 in a 1576-dword root: that mid-buffer overwrite would need a
separate targeted CPU observation around the known old completion address if
it persists. The shorter 1330-dword roots do include that address in their
captured tails. Keep that limitation explicit when interpreting the next run.

## Round 11 validation and exact reruns

- Default runtime release suite: **118 passed**, GPU/private checks ignored.
  New tests exercise a live stream exceeding the former work limit, exact
  event-cap exhaustion without an unreported store, original-event dedup,
  label budgets at zero/partial/exact capacity, and reset limit restoration.
  Existing call/chain-loop and malformed-packet regressions still pass.
- Private CPU r10 tests: **2 passed**. The old live cap reproduces 564's exact
  fault VA and withholds its final EOP; current live limits execute all 24 roots,
  81 labels and the interrupt. The second check proves 565's admission/provenance
  facts and continued rejection of its damaged snapshot.
- New ignored GPU replay uses **live Session limits**, requires actual draws,
  only named no-output refusals, all 81 labels, actual final stored label and
  interrupt, and no Error. It builds but reaches this sandbox's known Vulkan
  `ERROR_INCOMPATIBLE_DRIVER`; Metal validation remains required.
- Release `opgpu` build, changed-file formatting and `git diff --check`: **PASS**.
  No kernel change/module rebuild, Sony material in git, architecture/ADR edit,
  console probe, commit, merge, push or bead closure. Beads remains inaccessible
  through the external Dolt `LOCK` permission error.

```bash
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r10_ -- --ignored --nocapture

# Working Metal session, with the same live limits that S24 uses:
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_live_budget_executes_submit_564_and_completion_interrupt \
  -- --ignored --exact --nocapture
OPGPU_SETUP_R9_DIR=/private/tmp/t5-setup-r9-s24/runs/setup-r9/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r9_terminal_nop_executes_submit_541_and_completion_interrupt \
  -- --ignored --exact --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu

# Prepared S24, not run here; no kernel changes, reuse both r9 modules.
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r11-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r11-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r11 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r11-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

## Round 10 implementation record

2026-10-27, round 10 on `t5/ib-nop-tail`, based on `t5/setup-page` at
`5692d25`. Owner decision: **accept now, verify on the console later**.

**Round-10 status: the bounded terminal-NOP candidate was implemented, ASSUMED.**
Console semantics and a live S24 result remain OPEN. No kernel code changed;
the round-9 modules can be reused. Earlier round statuses below are historical.

## Round 10: ordinary NOP exhaustion at the submitted IB boundary

**ASSUMED, accepted 2026-10-27:** in PM4 execution, a type-3 ordinary NOP
(opcode `0x10`) whose header is inside the submitted extent but whose body
extends past the IB end exhausts that IB. Ignore its partial body and end that
IB there. The next root starts independently; a nested IB returns to its
caller. The submitted dword count is preserved, with no read past it, guessed
larger IB, or synthesized label/interrupt. Completion comes only from actually
executed packets, followed by normal whole-submit completion. All other
truncated packets remain `BadPacket`; predicate/reserved-header checks and
the special header-only padding NOP keep their existing behavior.

Evidence: **MEASURED S24 r9 submit 541**, under
`/private/tmp/t5-setup-r9-s24/runs/setup-r9`: the ioctl-entry descriptor,
admission descriptor/CPU tail and host extent all name **670 dwords** for the
faulting root. This is **ShellUI's own submission**. Its final ordinary
count-zero NOP header is in range, with its body outside that extent. This
establishes the extent supplied through the pipeline; console CP behavior
remains unmeasured. No Sony kernel was read or analysed.

The runtime keeps `Walker::Truncated` as a bounded structural observation and
handles only the ordinary-NOP case as execution exhaustion, logged as
`nop_ib_end`. It does not acquire missing body bytes. The assumption, evidence
and OPEN probe are recorded beside that branch and in
[the parsing rule](../../graphics/protocol/SPEC.md#pm4-submitted-extents).

The private r9 replay uses **`draw-textures-06.opgpdump`**, containing the real
submit **541 / 15 roots** and its existing state seed, without modifying either
the PM4 or descriptors. Roots **5 and 8** both end in truncated count-zero NOPs;
root 5 equals the separate admission and consumed captures. The test requires
both exhaustion observations, execution of the later root's interrupt-enabled
EOP, its actual stored label value, no Error, and SubmitComplete for 541.
The GPU variant requires executed draws and accounts for every skip by the
`skipped_no_output_contract` refusal counter; all other refusal reasons fail
the test. The 2026-10-27 Metal follow-up below corrects the original zero-skip
assertion.
Private bytes, images and binaries stay outside git.

The console probe remains **OPEN** as specified under
[NOP past the IB end](#nop-past-the-ib-end--open). An authored
[experiment payload](../../tests/experiments/t5_ib_nop_tail.c) fits the existing
host conventions: stack state, own direct memory/GC/kqueue, no writable data
sections, static helpers and an eight-second host watchdog. Its
[case matrix and compile commands](../../tests/experiments/t5_ib_nop_tail.md)
cover complete/type-2/header-only controls, count zero and larger counts,
partial bodies, mapped out-of-extent sentinel storage, independent completion,
length ±1, a truncated non-NOP and subsequent valid-submit recovery. It does
not open VideoOut; the valid-flip/reset recovery part of the probe remains OPEN
for an own-VideoOut follow-up. **The payload was not run.**

### Round 10 validation and exact commands

- Default runtime release suite: **115 passed**, GPU/private checks ignored.
  New CPU cases cover count zero, larger counts, partial bodies, invalid NOP
  flags, truncated non-NOP/Type-0, next-root EOP/label/interrupt, and nested return.
- Private r9 synchronization-only replay: **PASS**, submit 541 and its actual
  completion label/interrupt event execute. Updated r4/r8 replays: **PASS**.
- Release `opgpu` build, changed-Rust-file formatting and `git diff --check`: **PASS**.
- Private r9 GPU replay: builds, but execution stops at Vulkan instance creation
  with `ERROR_INCOMPATIBLE_DRIVER` in this sandbox. **GPU validation is OPEN**;
  the required replay must run on the supervisor's working Metal session.
- All nine console-probe variants compile with `-Wall -Wextra -Werror` and no
  `.data`, `.bss`, `.data.rel.ro` or `.got` section. No console connection/run.
- No kernel change or module rebuild, architecture/ADR edit, Sony material in
  git, commit, merge, push or bead closure. `bd show op-xe1.12` and
  `bd update op-xe1.12 --claim` fail opening the external Dolt `LOCK` with
  `operation not permitted`; the supervisor must update the bead.

From this worktree:

```bash
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
OPGPU_SETUP_R9_DIR=/private/tmp/t5-setup-r9-s24/runs/setup-r9/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r9_terminal_nop_completes_without_gpu -- --ignored --exact --nocapture
OPGPU_SETUP_R8_DIR=/private/tmp/t5-setup-r8-s24/runs/setup-r8/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r8_descriptor_extent_and_next_root_interrupt -- --ignored --exact --nocapture

# Working Metal session:
OPGPU_SETUP_R9_DIR=/private/tmp/t5-setup-r9-s24/runs/setup-r9/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r9_terminal_nop_executes_submit_541_and_completion_interrupt \
  -- --ignored --exact --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu

# Prepared S24 command, not run here. Both unchanged r9 modules are reusable.
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r10-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r10-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r10 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r10-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

## Round 10 follow-up: the named no-output refusals

2026-10-27, follow-up on `ef04e11`. **Test fixed; execution unchanged.** The
supervisor's Metal replay reached submit 541 with two intentional
`skipped_no_output_contract` refusals, then failed our overstrict zero-skip
assertion. The test now snapshots refusal counters immediately before submit
541, requires every counter increase to have that reason, and requires its
counter delta to equal the submit summary's entire `skipped_draws` count.
It still requires executed draws, no fault/Error, both bounded NOP exhaustions,
the actual later EOP label/value/interrupt selector, and SubmitComplete 541.
It does not hard-code a skip count or accept other named refusals.

### Evidence and hardware operation

**MEASURED private snapshots:** audited the complete saved MAP/PM4 state in
`/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs/` and
`/private/tmp/t5-setup-r9-s24/runs/setup-r9/opgpu-ibs/`, with the existing
`rectangle_capture_snapshots`, state derivation and reachable-program decoder.
Exploratory audit code/logs remain under `/private/tmp/t5-no-output-*`, outside
git. No Sony bytes, instruction listing, images or binary were added here.

The older layout capture `draw-textures-05.opgpdump`, submit **536**, contains
**28** such draw occurrences: fourteen in root **8**, then the same fourteen
again in root **14**, which aliases root 8's address. Each occurrence follows
CLEAR_STATE without rebinding a valid colour target. The other roots with the
corresponding UI shader classes do bind a target. Do not count
`draw-textured-67.opgpdump` as another run: it duplicates this submission.
R9's `draw-textures-05.opgpdump` / submit 538 has fourteen captured no-output
draws; `draw-textures-06.opgpdump` / **submit 541** has the **two** reported on
Metal in root 8. These are per-capture counts, not an assumption that every
submit or run must contain 28. The archived r9 live run stopped earlier at the
truncated NOP; its final refusal counter is fourteen.

All audited occurrences share this state:

| State | Captured value | Interpretation |
| --- | --- | --- |
| Draw/stages | Auto, 4 vertices, initiator 2, one instance; stages enable 0 | Ordinary VS/PS graphics path, no extra geometry/tessellation stages |
| Primitive | 6 | **Triangle strip**, forming a quad; hardware RECTLIST is **17**, not 6 |
| CB target/shader masks | Both `0x0000000f` | Four MRT0 channels enabled by masks; masks do not bind storage |
| CB colour control | `0x00cc0010` | MODE=1, **CB_NORMAL**, ROP3=copy; MODE=0 would be CB_DISABLE |
| All eight CB slots | BASE/INFO/CMASK/FMASK all zero | FORMAT=INVALID; no colour attachment or compression surface |
| DB depth control | `0x00700794` | STENCIL_ENABLE=0, Z_ENABLE=0, depth bounds=0; Z_WRITE_ENABLE=1 is not an enabled depth attachment |
| DB stencil ref/masks | `0x01ffff00` | Test value 0, read/write masks 255, operation value 1; no stencil enable |
| DB target/metadata | Z_INFO=0, STENCIL_INFO=0, HTILE_BASE/SURFACE=0 | Invalid depth/stencil formats, HTILE disabled |
| DB render/override controls | RENDER_CONTROL=0, both overrides=0 | No clear, depth/stencil copy, resummarize or compression-disable pass requested |
| Query/streamout state | DB_COUNT_CONTROL=0; streamout config/buffer config=0 | No enabled Z-pass query or streamout destination |
| DB shader control | `0x10` | No depth/stencil/mask export; EXEC_ON_NOOP and EXEC_ON_HIER_FAIL clear |

**READ primary contracts:** the primitive and CB mode values are defined in
[AMD's GFX7 enums, Linux v6.12](https://github.com/torvalds/linux/blob/v6.12/drivers/gpu/drm/amd/include/asic_reg/gca/gfx_7_2_enum.h#L40)
(`VGT_DI_PRIM_TYPE`, `CBMode`). MODE 2/3/4/5 select fast-clear elimination,
resolve, decompression and FMASK decompression respectively; none is selected.
[Mesa's GFX7 register definitions](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/amd/registers/gfx7.json)
define the CB MODE, DB enable, stencil-mask, metadata and render-control fields;
the local matching catalog is mesa-ps4 commit
`fbae286fd75643f0ee99bfcd7d102f675cfd6996`, `src/amd/registers/gfx7.json`.
[Mesa's CB binding code](https://fuchsia.googlesource.com/third_party/mesa/+/refs/tags/gitlab/mesa-22.3.6/src/gallium/drivers/radeonsi/si_state.c#75)
identifies FORMAT=INVALID as disabling an unbound colour buffer. Its
`si_emit_db_render_state` separately programs DB clear/copy/decompression
controls. The captured controls do not describe a CMASK/HTILE operation.
These observations support **no writes to colour/depth/stencil/compression
surfaces from these draws**, rather than a missing metadata pass to emulate.

### Pixel shaders, other observables and caller intent

**READ private reachable shader metadata:** the layout capture's 28 draws use
the ordinary colour/background/text pixel-shader classes: two 57-dword,
two 341-dword, and twenty-four 67-dword PS occurrences. Each exports colour
to MRT0. The textured classes sample images; the colour class reads constants.
None contains buffer/image/flat stores, atomics, DS/GDS operations or MRTZ
exports. The shared VS and its reachable fetch subroutine likewise have
loads, arithmetic and position/parameter exports, with no memory stores.
The r9 replay's two no-output draws use the 57- and 341-dword classes.
These are normal UI programs with their framebuffer outputs unbound, not
special clear/resolve/decompression shaders.

There is still a distinction between no framebuffer result and a universal
no-op contract. Shader reads/fetches can have faults and cache/timing effects;
hardware statistics may observe work. Both VS and PS contain a thread-trace
marker instruction: AMD's [Sea Islands ISA, section 12.5 / page 12-43](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/sea-islands-instruction-set-architecture_0.pdf)
defines its trace-stream effect. The captures do not establish console trace
configuration. Nor should one assume that the entire PS runs: the captured
no-op execution controls are clear. [Mesa's shader-control programming](https://fuchsia.googlesource.com/third_party/mesa/+/refs/tags/gitlab/mesa-22.3.6/src/gallium/drivers/radeonsi/si_state_shaders.cpp#1894)
distinguishes side-effecting shaders using EXEC_ON_NOOP / EXEC_ON_HIER_FAIL
and Z_ORDER. A snapshot is not a measurement of which waves a console launches.

**INFERENCE / OPEN caller purpose:** the state is consistent with redundant
or preparatory UI draw-list work whose render-target binding is left empty.
It does not establish intentional shader warm-up, a synchronization primitive,
or a particular userspace relocation/ownership defect. There are render-target
relocation markers in these streams, but no identified producer or contract
that authorizes replacing an absent attachment. Determining intent requires
following the userspace emitter/relocation at that root occurrence, or an
own-object console comparison of the same state with and without attachments,
including shader read/fault, trace and query observables. No retail kernel
access or console probe was performed.

### Relationship to the interleaved setup text

The 24 text-program occurrences above are duplicated attachment-free work;
they cannot directly write or stencil-mask the visible text or transform its
source through an HTILE/CMASK pass in this state. The visible text comes from
separate draws with a valid colour target. The existing private CPU regression
again passes: complete 48-pixel R8 line textures produce adjacent paired line
geometry and white glyph RGB with varying alpha; depth/stencil is inactive.
The attachment-free occurrences do not match an entire visible draw's shader
user-data, draw and viewport state, so a shared PS alone does not prove they
are exact duplicates of the visible lines.

**OPEN:** a shared command/resource-generation or relocation defect might
explain both an empty binding and a later text symptom. Frozen snapshots do
not prove or exclude that common cause. There is no evidence here that adding
stencil, metadata emulation or rendering these draws to a guessed target fixes
interleaved lines. Retain the named refusal. **No rendering execution change is
justified by the established contract.**

### Follow-up validation

- Default release suite: **115 passed**, private/GPU checks ignored.
- Private submit-541 synchronization replay and paired-text CPU regression: **PASS**.
- Exploratory snapshot/program audits: **PASS**, layouts and r9; metadata above.
- Revised Metal assertion compiles; its GPU path still needs the supervisor's
  working Metal session (this sandbox's known Vulkan instance-creation failure
  remains). No new GPU success or console result is claimed.
- Formatting and `git diff --check`: **PASS**. No runtime, kernel, protocol,
  architecture/ADR or console-payload change; no commit or bead closure.
  Beads is still inaccessible through the external Dolt `LOCK` permission error.

The exact private GPU rerun command in **Round 10 validation and exact commands**
above is unchanged. CPU text rerun:

```bash
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_text_lines_have_paired_geometry_without_stencil \
  -- --ignored --exact --nocapture
```

## Round 9 implementation record

2026-10-27, round 9 based on supervisor commit `bbf0046`.
The supervisor reports 14 setup GPU checks passing on Metal for round 8.

**Round-9 status: the execution root cause was OPEN, not fixed.** That round
establishes the fault/timeout/reset sequence, checks the descriptor units
against the userspace caller, and adds admission observations and regressions.
It does not change execution, synthesize a missing fence, extend an IB, or
accept the truncated NOP. Both modules were rebuilt from the current tree;
there is no new kernel execution change in this round. Earlier round statuses
below describe their respective implementations, not a successful live result.

## Round 9: the Hp3d wait and the post-reset display

Source: `/private/tmp/t5-setup-r8-s24/runs/setup-r8`, build `bbf0046`, and
`/private/tmp/t5-setup-r8-s24/frames`.

**MEASURED / READ userspace:** the compositor helper at module offset `0xa6c0`
sets a two-million-microsecond timeout and calls its kevent wrapper at `0xa715`
using the queue stored at module-global offset `0x570f8`. A negative result
takes the `Hp3d time out` path, then the reset routine at `0xa7c0`.
The only interrupt-enabled (`int_sel=2`) EOP in submit 524 is in **root 11**.
The root-5 packet fault prevents that packet, its label and the completion
interrupt from executing. No retail kernel was inspected.

| Guest time, ms | Observed action |
| ---: | --- |
| 195041 | Submit 523 completes; GRAPHICS filter -14 / ident `0x41` is delivered |
| 195051 | Submit 524 begins export/transport |
| 218070 | Submit 524 retires with BadPacket after 23,018,568 us; no completion interrupt |
| 220072 | The compositor leaves its wait and invokes its diagnostic path |
| 220073–220075 | Reset path: unsupported GC `0xc0088111`, exception/client requests, GC reopen and `SceSubmitDoneSystem` recreation |
| 220092 | Ordinary flip of index 0 |
| 220094–246820 | Valid submit 525 executes, including queued setup work |
| 246821 | GRAPHICS `0x41` is delivered again |
| 246841 | Ordinary flip of index 1; saved **frame 32**, the setup page |
| Following submits | Three-root compositor clears and alternating ordinary flips |

There is a 2,002-ms gap from fault retirement to the diagnostic/reset path,
with **no GRAPHICS delivery between 195041 and 246821**. `deci.txt` contains
exactly one `Hp3d time out 0x8002003c` and one reset message, in that order.
Together with the userspace wait and the captured interrupt packet, this
supports the withheld-fence/interrupt explanation. DECI itself has no timestamp;
the reset time above is the correlated syscall sequence, not a DECI timestamp.
The numeric queue descriptor and the exact delivered kevent payload are not
retained in this run. The old registration observer incorrectly selected
`GnmCompositor` instead of the actual `GnmCompositor.elf`; it now observes
bounded Orbis registrations without a process-name filter.

**Frame 32 is after the fault and after reset entry**, not a pre-fault frame.
Its file time is `05:32:10.629507`; the fault capture is `05:31:41.848772`.
This corrects any interpretation based solely on the consecutive frame numbers.
The context continues to execute and present; 525 can still draw the page.
After its queued work is exhausted, the original compositor sends its clear
program. This is a single reset followed by black rendering, not another reset
loop or a dead host context. The captures do not establish the application-side
ownership transition that prevents new UI work from replacing those clears.

The registered ctx-2 / VideoOut-1 addresses remain `0xff2008000` (index 0)
and `0xff2800000` (index 1). There are 3,185 retained ordinary flips after
the fault, split 1,593 / 1,592 between those indices. Their metadata-only join
is `/private/tmp/t5-setup-r9-flips-after-fault.csv`. Frames 33..409 split
193 / 184 between indices 0 / 1, and every one has zero nonzero RGB bytes.
The 47 scanout errors in this run all concern **ctx 1 / VideoOut 0**, the
separate AV buffers; none is a ctx-2 post-fault export loss.

## Round 9: descriptor units and the complete longer stream

**READ userspace:** the `libSceGnmDriver_sys.sprx` descriptor builder at
`0x8c0` takes bits 2..21 of each caller-supplied DCB byte size, puts that
20-bit **dword count** in the fourth descriptor word, and uses bits 32..39
of the address. Its helper at `0x4cf0` passes queue, descriptor count and
the descriptor-table pointer to `0xc0108102`. This agrees with our
`orbis_gc_submit` layout and `gc.c` copyin/masks. `gc_exec.c` passes the
sanitized count unchanged to protocol SUBMIT. The runtime multiplies by four
once when acquiring bytes. No plus-one size convention was found.

The new private CPU regression uses the complete `draw-textures-04.opgpdump`
for submit 524, not just the short fault file:

- Root 5 names `0x1000100900`, **670 dwords**, kind 0. Its bytes equal both
  the admission and consumed fault copies and end in the same truncated NOP.
- Reading **1330 dwords at that same address from the pre-execution MAP dump**
  yields a complete stream with completion packets beyond byte 2680. Thus the
  longer generation was already present before execution; retrying the same
  670-dword fetch would not supply a missing body within the submitted extent.
- Its bytes 2612..2679 equal the next complete same-address admission. The
  later CPU changes visible in the short prefix affect relocation/timestamp
  fields, not that tail. Prior runtime label-write provenance does not identify
  a writer of the replacement tail.
- R8's other long root, root 8, is at **`0x1000000500`**, not the fault address.
  R7 really did contain both lengths at the same address in one batch; these
  two observations must not be conflated.
- All twelve roots are kind 0 and contain no indirect calls or chains. There
  is no captured in-stream size-patching packet explaining this boundary.

This is evidence of a descriptor/content generation mismatch, not proof of
the particular writer or ownership defect. The run lacks the **raw descriptor
table at ioctl entry** and a **CPU-view tail before export**. Consequently it
does not distinguish a stale table already supplied by userspace from a change
while awaiting admission, or a CPU-view/exported-page disagreement. It also
does not establish a legitimate submitted-root size-patching contract. The
runtime owns root descriptors by value; GPU writes to future root commands
through aliases are covered separately. No guessed larger extent is used.

[AMD's gfx7 emitter](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/amd/amdgpu/gfx_v7_0.c#L2124)
uses `length_dw`; its ring padding uses the header-only count-`0x3fff` NOP.
The local mesa-ps4 `src/gallium/winsys/amdgpu/drm/amdgpu_cs.cpp:353–379`
also distinguishes ordinary NOP bodies from that header-only padding encoding.
These conventions do not establish permission to overrun an IB with an
ordinary count-zero NOP. **NOP-past-end remains OPEN**, with the console probe
specified below; malformed packets remain rejected.

## Round 9: observations added at the missing boundary

`--opgpu-capture-admission-tails` is an opt-in S24 observer, with no kernel
PM4 fetch/decoder or execution-policy change. It records:

- The raw descriptor table at `graphics_ioctl` entry, **before graphics_lock**,
  including the original high/address and size/control padding bits.
- Each validated IB's last 64 CPU-readable bytes at `ib-admit`, **after the
  production descriptor copy and before pinning/MAP/host execution**.

Both records share pid/tid/entry sequence and retain guest milliseconds.
They enter the existing `gpu-captures.json` schema as `gc_descriptors` and
`gc_tail`, with explicit capture-stage metadata. Truncated/dropped reads stay
incomplete. A CPU-PROT_NONE tail can fault this observer; it never broadens
permissions or changes execution. Per-CPU reservations cap the sum at 8,192
tables of at most 4,096 bytes and 32,768 tails of at most 64 bytes. A hot CPU
can exhaust its share early; the budget aggregates and DTrace errors remain
part of the evidence. The doubled table/tail budgets leave room for submit
524 even if all compositor work stays on one of the run's eight CPUs.

This is preparation for locating the defect, **not a black-screen fix**. The
next comparison is entry-table size/control → admitted size/CPU tail → host
admission/consumed bytes. A complete longer stream must not be substituted
for an older submitted extent. The authored default regression checks precisely
that refusal and then recovery on a subsequent correctly sized submission.

### Round 9 validation and commands

- Runtime CPU suite: **111 passed**; the new R8 private evidence test also passes.
- Observer/parser/composition/launcher suite: **30 passed**. This checks the
  opt-in wiring, stage identities, capture bounds, incomplete dumps and composed
  DTrace pointer types. Guest DTrace/CTF compilation of the new observer and a
  live Metal rerun are still required; host composition is not that validation.
- Both modules: **63 C translation units**, compile/link PASS, outputs under
  `/private/tmp/t5-setup-r9-build`. The build uses the same installed FreeBSD
  cross-toolchain/generated headers and private build procedure as round 8.
- No GPU execution assertion changed. No Sony bytes/binaries/disassembly were
  added to git; no architecture/ADR, pins, patches or FreeBSD source was edited.
  No commit or bead closure; Beads storage remains unavailable through its lock.

```bash
python3 /private/tmp/t5-setup-r9-build/build_modules.py
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
PYTHONPATH=tests/orbis python3 -m unittest \
  test_gpu_capture test_gpu_ipc_trace test_syscore_trace test_s24_nodraw
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
OPGPU_SETUP_R8_DIR=/private/tmp/t5-setup-r8-s24/runs/setup-r8/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r8_descriptor_extent_and_withheld_interrupt -- --ignored --exact --nocapture

# Metal:
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture

MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r9-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r9-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r9 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r9-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

## Round 8 implementation record

2026-10-27, `t5/setup-page`, round 8 based on supervisor commit `97a5caf`.
The supervisor reports all 19 setup GPU checks passing on Metal for round 7.
Private captures, shaders, images and binaries remain outside git. No commit,
bead closure, architecture/ADR edit, pins, build patches or FreeBSD source edit.

**Status:** implemented the closed-status query that caused false compositor
resets, retained exports after confirmed recoverable packet faults, and shared
all six protocol error constants between guest C and host Rust. Host regressions,
private CPU evidence checks, contracts and both module builds pass. The
strengthened GPU recovery/scanout check and live S24 need a Metal rerun. The
ordinary NOP remains strictly rejected; its hardware overrun question remains
OPEN. The new captures establish a stale short descriptor applied to a complete
longer command generation, without identifying the individual CPU writer.

## Round 8: what the display actually shows

Source: `/private/tmp/t5-setup-r7-s24/runs/setup-r7`, build `97a5caf`, with
frames under `/private/tmp/t5-setup-r7-s24/frames`. These observations correct
the earlier attribution of the reset loop solely to the submit ioctl's errno.

**MEASURED:** `console.log` contains no reset messages, but **`deci.txt` contains
3,765** `GnmCompositor Reset Sequence Start` messages and 3,764 `Game Close
detected` messages. The output channels must be checked separately. Repeated
`/dev/gc` reopening, `SceSubmitDoneSystem` recreation and the same status-query
failure already occur at about 15 seconds, before the truncated submit.

Registered compositor output, ctx 2 / VideoOut 1:

| Index | VA | Pitch | Format | Display tiling |
| --- | --- | ---: | --- | ---: |
| 0, alias 8 | `0xff2008000` | 1920 | BGRA8 sRGB | 1 |
| 1, alias 9 | `0xff2800000` | 1920 | BGRA8 sRGB | 1 |

There are 3,123 retained trace flip records after the fault: 1,562 name index 0
and 1,561 name index 1. Every corresponding retained flip-context record has
`eop=0`; submit 485 itself has `flip_token=0`. These are ordinary flips with
no dependency on the faulted submit. An exhaustive metadata-only join is saved
privately as `/private/tmp/t5-setup-r8-flips-after-fault.csv`.

The crucial sequence is:

| Guest time, ms | Action | Outcome |
| ---: | --- | --- |
| 187909 | Flip index 1 after submit 484 | Visible setup work |
| 212531 | Submit 485 faults at root 5 | ERROR; no SubmitComplete |
| 212550 | GC retirement of 485 | Old round-7 path revokes all exports |
| 214570 | Ordinary flip index 0 | Presenter records ctx-2 `BadAddress: unmapped` |
| 232668 | Submit 486 completes | Another complete UI batch executes |
| 232687 | Ordinary flip index 1 | **Frame 37**, the setup page |
| 232819 onward | Submit 487 and subsequent compositor clears | Later saved frames are black |

Frame 37's file time is about **20 seconds after** the fault files. It is not
an image proving only pre-fault rendering. The valid submit 486 targets
`0xff2800000`, the registered index-1 buffer, with tile index 10. Submit 484
also uses an offscreen tile-14 target at `0x1080a00000`, then samples it into
index 1. The private clear-program CPU regression derives the captured driver
clear, verifies black RGB exports and checks its target address and tile
addresses against the registered scanout layout. It finds no target/display
tiling disagreement.

All 773 retained submit descriptor records for submits 487 through 1259 have
exactly the three-root sizes `(144, 1024, 880)`, the compositor-clear shape.
The backend's final counters show the dominant original clear shader class
and 3,599 executed draws, including 49 textured draws. Eleven intermediate
summaries after the error repeat the same cumulative 285 executed draws and
485 submissions; they are not eleven batches of new rendering. For saved
frames 38..436, 357 name index 0 and 42 name index 1; every one has zero RGB
nonzero-count. The supported explanation is ongoing reset clears, not an
uncompleted flip dependency or a permanently dead runtime context. The
withheld submit-485 suffix was not needed to render and flip the subsequent
complete setup batch. No replacement label or completion is justified.

## Round 8: false closed-client status is the reset trigger

**READ, userspace only:** the 11.00 `libSceGnmDriver_sys.sprx` export
`sceGnmSysIsGameClosed` (local orbdata name `hwzBUHtAZeE`, entry `0x35d0`)
calls the helper at `0x5490`. That helper submits **`0xc0048115`** with a
four-byte output. It copies the result to its caller only if ioctl succeeds.
The export ignores the helper's success result and returns its local output
word. On ioctl failure that word is unwritten. The compositor calls this
export at module offset `0xa731`; a nonzero result enters the `Game Close
detected` / reset path. No Sony kernel was read and no code bytes or
disassembly have been added to this repository.

**MEASURED:** our exact query returns ENOTTY repeatedly, starting at guest
15023 ms, leaving that wrapper without its required output. This is an
independent defect preceding submit 485. The previous round's errno correction
could not fix it. The host regression poisons the output, then exercises the
production ioctl to verify a complete four-byte open-status reply, canary
preservation, quarantine status, interrupt propagation and owner isolation.
The authored guest boot probe also checks the reply and an invalid pointer.

**IMPLEMENTED / ASSUMED virtual-client lifecycle:** the existing single virtual
GC client reports open while its address space retains execution authority,
including after a recoverable BadPacket. It reports closed after the address
space is quarantined. The query uses the address-space gate and changes no
fences, buffers or GPU state. This supplies meaningful status rather than
leaving the output untouched. Cross-title closure notifications are outside
the existing per-address-space virtual-client model; this is not a claim to
have measured the retail system-wide client lifecycle. The name/envelope are
READ facts, while that virtual lifecycle remains explicitly ASSUMED in the
contract. No process-name or shader-identity execution policy was added.

## Round 8: fault retirement and shared errors

The review of `gc_exec.c` confirms a round-7 defect: it converted the errno only
**after** revoking every export. The runtime had explicitly retired execution,
so that revocation was unnecessary and made the first ordinary post-fault
scanout fail. `gc_retire_submit` now classifies the matched error before deciding
to revoke. A confirmed recoverable BadPacket releases `gpu_busy` but retains
the same export objects, confirmed MAP extents and page holds. Subsequent valid
submits reuse them. A real VM revoke still unmaps and releases them exactly
once. Unmatched/malformed errors, BadAddress, transport errors, timeouts and
failed cleanup retain the existing revoke/quarantine path. The host test runs
the production retirement helper and checks those references, holds, MAP-send
counts and the subsequent legitimate revoke.

There is also a cancellation distinction: removing a failed submit's pending
flip token is successful **cleanup**, without sending FLIP or FLIP_DONE.
`orbis_dce_finish(..., false)` now returns zero after that cancellation, so it
does not replace a recoverable packet fault with a new cleanup EIO. Invalid
or repeated tokens still fail; a requested presentation on an inactive output
still fails. The DCE test checks queue retirement, unchanged send/event counts,
duplicate cancellation and inactive-output failure. No flip was associated
with the fault in this particular capture.

[Protocol errors.h](../../graphics/protocol/errors.h) is the single definition
of all six v1 ERROR codes. Both C modules include it; a dependency-free Cargo
build step generates the Rust protocol constants from it. Runtime fault
encoding and guest decoding/retirement use these names. A wire-ABI test checks
that the catalogue still has the documented values. This adds no transport
message or error code.

Proposed chapter-09 amendment text: protocol-v1 ERROR values have one shared
C header; the existing host Cargo build generates its Rust constants from that
header without adding a dependency or a protocol message. This removes duplicate
wire definitions rather than adding another source of protocol knowledge.

## Round 8: what the later IB generation proves

At submit 485 admission, the 670-dword root-5 copy is **byte-identical to the
prefix** of the complete 1330-dword same-address root-11 copy. Its NOP at byte
2676 is a valid interior packet of that longer stream, but is truncated by
the earlier descriptor. The next complete same-address admission, submit 486,
has the same final 80 bytes of that short prefix. Both longer streams parse
completely and contain completion packets beyond the short descriptor's end.
The new private regression checks these facts and continued strict rejection
of the short stream.

This establishes a command-generation/descriptor mismatch already present at
admission, with a complete longer generation present in the same batch. It
rules out a general dword-count conversion error and does not support accepting
an ordinary NOP past an IB boundary. Eight earlier recorded runtime timestamp
writes overlap part of this region; **none matches admission**, and none
explains the replacement tail. The capture does not identify the individual
CPU writer's PID or instruction address. False reset/reinitialization gives
a concrete lifetime disruption to remove, but attributing this particular
CPU write to a specific reset remains an inference pending another run. No
padding exception, guessed size, packet repair or fabricated EOP was added.
The console experiment under **NOP past the IB end — OPEN** below is unchanged.
Live text quality likewise needs the new S24; no stencil enable was inferred
from inactive stencil masks.

### Round 8 validation and exact commands

- Full runtime suite: **110 passed**, GPU/private checks ignored.
- Host transport/export/GC/DCE suite: **7 passed**, with ASan/UBSan C harnesses.
- Vhost library: **26 passed**, including the shared error-code wire ABI.
- Both round-7 private CPU evidence checks pass (longer generation and black
  clear shader/scanout layout).
- Contract check passes. Both modules compile/link from **63 C translation
  units**, using the same installed cross-toolchain and generated headers as
  round 7, with all outputs under `/private/tmp/t5-setup-r8-build`.
- The GPU recovery test now also reads the registered scanout and compares its
  complete RGBA image with recovered guest target memory. Its new assertions
  require the Metal run; this sandbox cannot create a Vulkan instance.

```bash
PYTHONPATH=tests/orbis python3 -m unittest \
  test_opgpu_events test_opgpu_batch test_gc_exports test_gc_boot test_dce_exec
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/transport/vhost/Cargo.toml --lib
python3 tools/contracts/contracts.py check

OPGPU_SETUP_R7_DIR=/private/tmp/t5-setup-r7-s24/runs/setup-r7/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r7_short_descriptor_already_names_the_longer_generation \
  -- --ignored --exact
OPGPU_SETUP_R7_DIR=/private/tmp/t5-setup-r7-s24/runs/setup-r7/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r7_driver_clear_targets_registered_layout_and_outputs_black \
  -- --ignored --exact

RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_gpu_fault_then_valid_draw_and_flip_recovers -- --ignored --exact --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture
```

Fresh S24 uses both rebuilt modules. Dependency capture starts immediately,
since removing resets can change submit numbering:

```bash
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r8-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r8-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r8 --wait 600 \
  --module /private/tmp/t5-setup-r8-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r8-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r8-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0
```

Beads remains inaccessible through the shared Dolt lock permissions. No bead
was closed, and no commit, push or Dolt sync was attempted.

## Round 7: generation evidence and compositor recovery

Source: `/private/tmp/t5-setup-r5-s24/runs/setup-r5`, build `d376602`.
Frame 37 shows the setup page; subsequent frames are black.

**MEASURED:** the eight preceding same-address admission captures are complete
and parse without a terminal packet error. Submits 495, 492, 488 and 487 each
use the same 670-dword length as the faulting submit 502. The other four
preceding captures use 548 dwords. All are root kind 0, with no chain involved.
In each preceding 670-dword stream, an EOP ends exactly at dword 670. In submit
502 that epilogue has been replaced with additional shader-register setup,
ending in an ordinary COUNT=0 NOP at dword 669 whose body is outside the descriptor.
Only 21 dwords differ from the saved submit-495 stream; the replaced epilogue
starts at dword 653. This is changed buffer content, not evidence for a general
plus-one or byte-versus-dword size rule.

Admission and consumed bytes agree (FNV-1a64 `9573ab9888d67bc1`). The final
80 bytes also agree with the fault-time reread. The runtime's recorded writes
do not account for the replaced tail. Therefore this submit did not acquire a
valid tail and subsequently corrupt it with its own timestamp write. It
acquired an already mismatched buffer/length generation. These snapshots still
do not identify the producer write, distinguish unfinished construction from
recycling before acquisition, or prove that the *particular* producer descriptor
length was correct. A root fix for that ownership boundary is **OPEN**.

The ordinary capture file budget had already expired: submit 503's later
5320-byte same-address admissions have metadata but no bytes. Capture now
saves every matching descriptor from the **next two** same-address submissions
as `fault-NN-following-MMM.bin` and `fault-NN-following.jsonl`, independently of
that exhausted budget. This permits a direct comparison with the next longer
complete generation. It is bounded by the existing 16-MiB admission limit and
eight-fault limit; it never repairs or supplies execution bytes. The synthetic
capture regression checks both descriptor occurrences, the two-submission
limit, valid later tails and reset. The private round-5 regression independently
checks the preceding complete streams and continued rejection of the malformed tail.
The separate NOP-past-end hardware question and console probe below remain **OPEN**.

**MEASURED black-screen path:** `trace.txt` records submit 501 taking
27,076,944 microseconds, submit 502 taking 24,445,455 microseconds, then
`/dev/gc` submit ioctl returning errno 22 at 209199 ms. `deci.txt` subsequently
contains repeated `GnmCompositor Reset Sequence Start`, reset flags and
SubWindow error `0x802900ff`. Submit 503 succeeds; later submits execute the
compositor's simple clear. The runtime context was not dead. The guest keeps
submitting black reset output after the synchronous ioctl error.

**IMPLEMENTED:** transport RX delivers a matched execution ERROR to the owning
GC callback, once. The callback records and prints its context, submit and
fault code. GC distinguishes that confirmed execution failure from an ioctl
admission failure. A matched BadPacket still aborts execution, emits
ERROR, withholds later EOPs and SubmitComplete, cancels a submit-associated
flip and retires/revokes backing safely. Its admitted ioctl returns zero and
the context remains available. MAP errors, invalid requests, mismatched IDs,
transport loss, timeouts, BadAddress and failed cleanup retain error returns. An ERROR
arriving after terminal completion cannot change the outcome.

The admission/execution distinction is supported by the independent retail
S01 observation in [s01_gc_submit.app.expected](../../tests/experiments/s01_gc_submit.app.expected):
an unmapped IB passed the submit ioctl, then faulted asynchronously. That
measurement killed the title; it does **not** establish retail recovery from
malformed PM4. Keeping the context alive here is the explicitly requested
emulator policy, not a claim about unmeasured retail NOP or reset behaviour.
No successful GPU completion or replacement fence is manufactured. The existing
BadAddress error policy is unchanged; this change is scoped to malformed-packet
execution faults.

## Round 7: text evidence

The 28 no-output draws are not stencil-mask writes: `DB_DEPTH_CONTROL =
0x00700794` has STENCIL_ENABLE and Z_ENABLE both clear. The nonzero stencil
reference/write masks do not enable stencil, and these draws have no bound DB
target. The associated visible UI draws likewise have inactive depth/stencil,
full-screen screen scissor, unrestricted window/generic/viewport scissors, and
clip-rectangle rule `0xffff`. Implementing stencil would not affect this state.

The older full dependency captures under
`/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs` contain the text
source images. A private detile inspection confirms complete, correctly paired
sentences. They are separate R8_UNORM line textures with 48-pixel height; their
CPU vertex/fragment execution yields adjacent first/second-line rectangles,
white RGB and varying glyph alpha. The new private CPU check verifies those
properties across the saved line draws. No captured text images enter git.

The new GPU comparison executes twelve distinct captured line draws once from
their register snapshots and compares GPU pixels with interpreter samples at
each line's own coordinates. It deliberately avoids patching original IB bytes:
multiple root descriptors alias the same command storage, so patching one root
occurrence also changes the others. It detects position/texture mismatches that
the existing nonuniform-pixel and label-ordering tests cannot establish.

**OPEN:** the round-5 run did not select full texture dependency dumps, so it
has no contemporaneous vertex constants or texels for the live interleaved
frame. The old immutable captures cannot determine whether the live draw read
another resource generation during the multi-second submit or whether a GPU
lowering error caused the displacement. There is no substantiated rendering
fix for this issue yet. The GPU comparison and the delayed dependency capture
below distinguish these cases without widening draw admission.

### Round 7 validation and exact commands

Host transport, batch, export and DCE checks: five tests pass, including
ASan/UBSan C harnesses. Both changed kernel translation units and complete
`orbis.ko`/`opgpu.ko` compile and link with the installed FreeBSD cross toolchain
(63 C translation units); outputs are private under `/private/tmp/t5-setup-r7-build`.
The full runtime suite passes 110 checks, with GPU/private checks ignored.
Both new private CPU evidence checks pass. The new GPU comparison reaches
execution but cannot create Vulkan here (`ERROR_INCOMPATIBLE_DRIVER`); its
pixel assertions are unverified on Metal.

```bash
PYTHONPATH=tests/orbis python3 -m unittest \
  test_opgpu_events test_opgpu_batch test_gc_exports test_dce_exec
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml

OPGPU_SETUP_R5_DIR=/private/tmp/t5-setup-r5-s24/runs/setup-r5/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r5_generations_reject_replaced_truncated_tail \
  -- --ignored --exact

OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_text_lines_have_paired_geometry_without_stencil \
  -- --ignored --exact

RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --skip private_ --nocapture

OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_text_gpu_matches_cpu_line_positions_and_samples \
  -- --ignored --exact --nocapture
```

S24 must use **both rebuilt kernel modules** for the fault-admission fix:

```bash
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r7-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-r7-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r7 --wait 600 \
  --module /private/tmp/t5-setup-r7-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r7-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r7-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 480
```

Beads remains unavailable in this sandbox (`openat LOCK: operation not permitted`
for the shared Dolt database). No bead was closed or exported and no git commit
or remote sync was attempted.

## BadPacket: timestamp publication into recycled command storage

**MEASURED, private captures:** this is not a missing register window or a PM4
length-decoding error. The runtime's previous timestamp occupies the next
command generation's packet header before admission. Admission and consumed
bytes agree in all three relevant captures:

| Run | Fault submit | Root length | Bad header byte offset | Admission FNV-1a-64 |
| --- | ---: | ---: | ---: | --- |
| setup-capture | 657 | 670 dwords | 2164 | `dd8ef19553e2ada5` |
| setup-provenance | 498 | 670 dwords | 2164 | `57ea2c609f0f5161` |
| setup-layouts | 548 | 1576 dwords | 2652 | `07e17c0bc0b2fa80` |

All use root VA `0x1000000500`. In the first capture the walker sees a Type0
write to register dword 1. The eight-byte timestamp spans a NOP payload at byte
2160 and the following header at 2164. That header should be public
`SET_SH_REG`, base dword `0x2c00`, offset `0x14`, four PS sampler user-data
words. The damaged high timestamp dword is not a legitimate SET register packet.
SHA-256 of that admission copy is
`d9e438e13f938bf7643252e3e79095847ef5db0dbbf90f4430531dc9bafb9adc`.

In setup-provenance, physical overlap and exact value identify submit 497's
EOP at `0x1000000d78`, destination `0x1000000d70`, width eight. Its old root is
2192 bytes, whereas submit 498's new generation is 2680 bytes. In setup-layouts,
the provenance identifies submit 546's timestamp at byte 2648 overlapping the
later header at 2652. The new fault also includes two physical MAP fragments;
the timestamp does not straddle their boundary. No register table was widened.
The already-corrupted bytes still fault; production never repairs a header.

**FOUND in the shared-RAM adapter:** `GuestRam::write` stores one volatile byte
at a time. The previous completion path used it for labels/timestamps, then
issued a release fence *after* the bytes. A guest polling a low word/nonzero
completion can observe completion before the high word is stored. It can write
the next header, which the remaining timestamp bytes then destroy. A fence
after those stores cannot make the scalar indivisible or prevent that reuse.
This is a reproducible publication defect matching the capture geometry;
end-to-end disappearance of the S24 fault remains a required measurement.

**IMPLEMENTED:**

1. Flush and wait for preceding draws, including guest colour/depth writeback.
2. For timestamp EOPs, sample the clock after that completed prefix.
3. Validate the entire label mapping before touching bytes. Pass all MAP
   fragments together through `Backing::write_release` and `CommandBacking`.
4. The real RAM adapter publishes one aligned native 32/64-bit atomic release
   store. Adjacent physical/host fragments are checked for contiguity. No
   timestamp byte is written after that publication, LABEL or SubmitComplete.
   Subsequent owned-root patching is private bookkeeping, not another RAM store.

Serialized replay backings retain their ordinary synchronous writes. Existing
ordered alias writes into pending command roots still work. Labels, timestamps,
interrupt selectors and malformed-stream faults have not been suppressed.

The two private regressions now include a positive immediate-recycle case and
a deterministic negative control modeling the old low-word/high-word store.
Their test-only counterfactual reconstructs the independently proved public
header; no captured bytes enter git. A 100,000-iteration real `GuestRam`
producer/publisher test checks the old timestamp cannot overwrite a recycled
header and that completed work is visible through release/acquire publication.
An ignored GPU test checks timestamp sampling sees completed target writeback.

## Setup rendering dependencies and noise

**MEASURED:** `/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/` has
721 submits, 694 executed draws, 249 textured draws, one error, three image-type
refusals, 88 depth/stencil refusals and 28 no-colour-target refusals. The captures
show these relevant resources; none is a cube/array, compressed image, thick
macro tile or nonzero mip view:

| Use | Image type/format | Layout |
| --- | --- | --- |
| Background and controller shading lookup | non-array **1D**, RGBA16_FLOAT (`DFMT=12`, `NFMT=7`) | linear aligned tile 8; 2160/4320 texels, pitches 2176/4352 |
| Console/cable/controller art | 2D RGBA8_UNORM | 1D thin micro tiling, tile 13 |
| Text masks | 2D R8_UNORM | tile 13, height 48, varying widths/pitches |
| Offscreen colour subsequently sampled | 2D RGBA8_UNORM | thin macro tiling, tile 14, 1920x1080 view, pitch 1920, allocation height 1088 |
| Display colour | BGRA8_UNORM component order | display macro tiling, tile 10, pitch 1920, height 1088 |
| Depth | D16_UNORM, stencil invalid, HTILE disabled | depth tile 0 with split microtiles, pitch 2048, height 1152 |

The PS with 177 dwords samples the same offscreen allocation that the preceding
background/controller passes target. Those producing passes were refused;
sampling the stale allocation explains the coloured blocks. The text shader
(67 dwords) produces white RGB with a varying alpha mask; it cannot generate
those coloured RGB blocks. The previously passed GPU layout differential
already covered linear, micro and macro colour-texture addressing. This round
adds RGBA macro-target writeback/feedback and D16 regressions, rather than
changing the checked tiling formula without evidence.

The full-screen background PS (131 dwords) was also refused for its 1D image.
Its `NUM_INTERP=0` shader reads pixel X/Y; this exposed a separate ABI bug that
made FragCoord unavailable without interpolants. Without the opaque background
refresh, prior text remains underneath subsequent scroll positions. In the
captured text submit, CPU vertex execution gives disjoint 48-pixel-high line
rectangles starting at Y=131, 179, 275, 323, 419, 467, etc. Viewport/window/
generic scissors cover the screen; there is no missing narrow scrolling scissor
to invent. The private audit asserts non-overlapping geometry within each text pass
and white source RGB. Submit 536 batches five frame groups and repeats two
IB addresses; background/composition draws separate those groups. A GPU regression refreshes an initially coloured target through the 1D
background after a texture update and checks that no old content survives.
Final visual confirmation is still required.

## Implemented rendering paths

- 1D image admission and descriptor-dependent MIMG operand counts in both CPU
  interpreter and SPIR-V lowering. X is followed immediately by explicit LOD;
  there is no fictitious Y coordinate, Y derivative, Y offset or Y border tap.
  Filtering, comparison, offsets and mip selection retain the existing rules.
- Pixel X/Y without interpolants, four consumed mesh parameters from five VS
  exports, and FRONT_FACE_ALL_BITS. Unused VS exports retain private storage;
  only consumed parameter triples cross the Vulkan interface.
- VOP3 comparisons writing an SGPR mask pair; CNDMASK ABS/NEG data modifiers
  preserve raw NaN/denormal bits. A nested EXEC complement is admitted only
  when its first mask belongs to the current outer visit: A & ~B is a subset
  of A. Existing cross-region/widening failures remain rejected.
- In-range scalar buffer loads can overwrite a prior mask destination. If the
  OOB path would require an unavailable whole-wave old value, it terminates with
  the existing named scalar-OOB refusal before any placeholder can affect pixels.
- Native D16 attachment LOAD, all eight comparisons and conditional writeback.
  Captured controls include `0x76` (ALWAYS/write), `0x16` (LESS/write), `0x52`
  (NOTEQUAL/read-only) and `0x22` (EQUAL/read-only). Depth-only prepasses rasterize
  with colour writes masked; colour+depth draws use the same guest depth plane.
  CPU tiling preserves the larger allocation's padding. Guest depth writes are
  committed only after shader status succeeds; a refused draw discards both
  scratch attachments. Colour aliases are flushed before loading a depth plane.
- NORMAL RGBA offscreen targets convert to/from Vulkan's retained BGRA image.
  Resident identity includes component order. The captured `0x40000504` blend
  uses SRC_ALPHA for alpha too; `0x65010504` retains separate alpha factors.
- The capture audit observes 28 colourless draws with inactive DB. Round 4
  incorrectly treated the preliminary instruction filter as proof of a complete
  no-effect contract. Round 5 explicitly refuses these draws with
  `skipped_no_output_contract`; it does not count them as executed. They remain
  distinct from real, supported depth-only prepasses.

Across the nine selected snapshot files (which repeat some submit classes), the
CPU audit admits every fixed state and program, validates 18 distinct modules
in native and spill form, and observes 28 no-output draws, nine depth-only draws
and 27 colour+depth draws. It also verifies the render-target-to-texture link.
There is no need to extend the texture selector for this evidence.

Supported depth is deliberately D16, one slice, one sample, without HTILE or
stencil. Separate depth read/write allocations on a writing draw and the
unproven bound-target disabled-Z/write combination remain named refusals.
Array/cube, compressed and thick/mip modes not used here remain explicit image
admission errors; they are not silently treated as 2D.

## Round 4: shader Memory fault in the depth-only pass

**MEASURED before the fix:** the supervisor's Metal/MoltenVK replay failed at
ctx 2, submit 534, IB 4, packet byte offset 3120, on the 52,374-index depth-only
draw. The new CPU interpreter test independently fails in its VS at vertex 0,
instruction dword offset **13**, opcode **`buffer_load_dword`**. Its computed
address is **`0x701081366030`**, length four. This instruction reads a V# in
`s[0:3]`, stride four, indexed by a VGPR whose current value is 12. The
descriptor allows that index; this is not descriptor OOB. The corresponding
four bytes at **`0x1081366030`** are readable through the captured MAPs.
The captures remain at `/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs`.

The exact fault chain is `gcn-spirv/src/mem.rs::buffer` → `read_bits` →
`translate`/`GraphicsAbi::mem_word` → `map_walk`. A 40-bit VA walk rejects the
fabricated high address and returns zero; `read_bits` calls
`fault_stop(Fault::Memory, instruction_offset, bad)`. `GraphicsAbi::fault`
atomically records `Fault::Memory.bit() == 16` in the draw status. After the
draw the executor turns that status into the reported `BadPacket`. This
explains the actual shader bit; native depth attachment/view errors use a
different path. Reading the captured index stream itself succeeds on the CPU.

**Root cause:** all three buffer base decoders used the generic SI/Mesa
48-bit field. The captured descriptor carries `0x70` in bits 47:40, which
therefore became spurious VA bits. Liverpool's buffer byte base uses bits
39:0. The public [shadPS4 buffer descriptor declaration](https://github.com/shadps4-emu/shadPS4/blob/main/src/video_core/amdgpu/resource.h#L13)
independently specifies a 40-bit base followed by eight padding bits (checked
2026-10-27). The generic [AMD SI guide, table 8.5](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/southern-islands-instruction-set-architecture.pdf)
does describe 48 bits; applying it unchanged to this target was the mistake.
Only field facts were used from the independent implementation; no code was
ported. The capture measures this particular nonzero padding value, not a
hardware sweep of all unused bits.

**IMPLEMENTED:** decode only word1[7:0] as base high in the interpreter's
`VSharp`, the recompiler's `VSharp::read` and `drawstate::BufferRsrc::base`.
This covers MUBUF, MTBUF and scalar `s_buffer_load_*`, including descriptors
loaded from guest memory. Decode precedes all offset arithmetic and resource
range checks. The generated Mesa register fields retain their generic layout;
plain `s_load_*` pointers and the final VA walk retain their original checks.
No draw is bypassed and no fault bit is suppressed.

**Regression evidence:**

- `private_setup_vertex_memory_without_gpu` reads the real index buffers and
  runs every distinct vertex of all depth-enabled draws in snapshots 00–07,
  with captured user SGPRs, MODE, register allocations and vertex IDs. It
  reproduces the original fault without Vulkan. With the fix: **36 draws,
  260,964 vertex executions** (indices deduplicated per draw), no interpreter
  memory errors. This includes nine depth-only and 27 colour/depth draws.
  The oracle models the captured single-instance launch, not rasterization.
- Authored CPU tests sweep all 256 padding combinations with nonzero high VA
  and stride, checking known words through MUBUF, MTBUF and scalar buffers.
  Negative controls preserve descriptor-OOB zeros, in-range unmapped faults,
  unmodified plain scalar pointers, and a final address of `2^40` that must
  fault even though the wrapped low page is mapped.
- Authored depth-only fixtures cover user SGPR and dynamically loaded V#s.
  CPU positions equal the unpadded control; native and spill SPIR-V validate.
  An ignored GPU regression compares the complete D16 allocation with the
  unpadded draw, asserts actual depth writes and preserves labels/completion.
- An ignored recompiler GPU test covers known scalar/untyped/typed loads with
  five padding values, direct and loaded descriptors, plus the final-VA
  overflow negative control. It is compiled and Clippy checked here, not run.

Round 4 validation: full runtime suite **102 passed, 51 ignored**; full GCN
suite **59 passed, three ignored**; full drawstate suite **46 passed, two
ignored**; private vertex audit and existing private layout/native/spill audit
passed. Recompiler named-error checks, runtime and GCN Clippy on all targets,
recompiler buffer-test Clippy, formatting, release backend build and
`git diff --check` passed. No GPU was created for these checks.

CPU reproducer:

```sh
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_vertex_memory_without_gpu -- --ignored --exact --nocapture
```

Exact Metal/MoltenVK reruns, from this worktree:

```sh
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_submissions_gpu_check_admission_and_label_ordering \
  -- --ignored --exact --test-threads=1 --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test buffer_rules setup_liverpool_buffer_bases_gpu_match_known_addresses \
  -- --ignored --exact --test-threads=1 --nocapture
```

The first command isolates the supervisor's failure; the second includes that
same private replay, the new synthetic depth-write regression and all previous
setup tests. GPU results remain unmeasured in this sandbox.

Proposed chapter 09 clarification for the supervisor: distinguish Liverpool's
40-bit V# byte base from the generic SI/Mesa 48-bit descriptor field. Decode
that field before offset arithmetic; retain final-address rejection rather
than folding arbitrary accesses into the guest aperture. No architecture or
ADR file was edited. `bd prime`/`bd show op-xe1.12` could not open the shared
Dolt database (`openat LOCK: operation not permitted`); no bead was closed.
Round 4 changes remain uncommitted as requested.

## Round 3 validation

CPU validation includes the full runtime suite (101 pass, 49 ignored), both private timestamp cases,
the private setup layout/module audit, vhost tests (25), all gcn tests (57),
the images suite (15 pass, six GPU tests ignored), CNDMASK payload/MODE checks and
the nested EXEC proof with eight existing rejection cases. Runtime/Vulkan/recompiler
Clippy, formatting, release backend build and `git diff --check` are checked.

One older aggregate `review_regressions_are_named_errors` unexpectedly invokes
its R2 GPU case after the CPU rejection cases. It stopped at Vulkan instance
creation with `ERROR_INCOMPATIBLE_DRIVER`; no GPU rendering ran. The new
CPU-only rejection test passes. All new GPU tests are explicitly ignored and
must be run by the supervisor; CPU/SPIR-V validation does not establish pixels.

Useful CPU reruns:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml
OPGPU_SETUP_FAULT_DIR=/private/tmp/t5-setup2-s24/runs/setup-capture/opgpu-ibs \
OPGPU_SETUP_PROVENANCE_DIR=/private/tmp/t5-setup-provenance-s24/runs/setup-provenance/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_ -- --ignored --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_layouts_validate_without_gpu -- --ignored --exact --nocapture
```

Metal/GPU commands, from this worktree:

```sh
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test images --test flow_regress --test valu_props setup_ \
  -- --ignored --test-threads=1 --nocapture
```

The first command includes complete private setup submit replays (snapshots 03,
05 and 07) with zero-refusal assertions, plus authored D16 comparisons,
depth-only/EQUAL prepasses, RGBA macro RTT feedback, alpha blending, 1D half-float
sampling, background refresh and timestamp-after-writeback tests. It also
reruns the two earlier setup GPU tests and the private CPU layout audit.

Fresh S24, using the existing kernel modules and the new release backend:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-setup-final-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-setup-final-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-final --wait 600 \
  --module /private/tmp/t5-setup2-s24/runs/setup-capture/iso/orbis.ko \
  --opgpu-module /private/tmp/t5-setup2-s24/runs/setup-capture/iso/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-final-s24/frames \
  --opgpu-capture-draw-class textures
```

Do not delay capture until submit 640: earlier runs showed that this misses the
first setup dependencies. Acceptance is no BadPacket or shader/image/depth
refusal, successful depth-only work, and clean controller-setup pixels while the
languages scroll. Keep all resulting captures and frames outside git.

In round 3, git staging was attempted and blocked by the sandbox: creation of the shared
worktree `index.lock` returned `Operation not permitted`. No commit or push was
made. Changes remain in the worktree; a review patch is also available at
`/private/tmp/op-xe1.12-setup-final.patch`.

## Round 5: review fixes and the round-4 live truncation

The preceding round's zero-refusal statements describe that implementation.
No-output draws now produce `skipped_no_output_contract`, including apparently
valid ones: output masks do not prove shader support or valid accesses. They
increment skipped/refusal counters and are never reported as `draw_executed`.
Ordered subsequent labels and SubmitComplete remain possible, with the refusal
explicitly logged. The private GPU replay permits exactly this refusal and
rejects every other refusal; its new name is
`private_setup_submissions_gpu_check_admission_and_label_ordering`.

The other two blocking findings are fixed at their execution paths:

- `textures::discover_inner` uses the same 40-bit Liverpool V# base as the other
  decoders. Its regression loads both T# and S# with `s_buffer_load_*` and checks
  padding values 0, 0x70 and 0xff against the same mapped descriptor table. A
  separate ignored GPU test checks resulting pixels.
- Draw compilation passes `DB_SHADER_CONTROL.DEPTH_BEFORE_SHADER` into the
  graphics ABI. It adds `EarlyFragmentTests` to the fragment entry only, leaving
  the vertex entry unchanged. The authored textured regression kills the right
  half of a rectangle: early tests must retain D16 writes there; late tests
  must preserve its old depth. Both halves retain the ordinary colour-kill rule.
  CPU tests validate the native/spill modules and the emitted execution modes.
  Sources: [Vulkan fragment operations](https://docs.vulkan.org/spec/latest/chapters/fragops.html)
  and the independently implemented
  [Liverpool lowering](https://github.com/shadps4-emu/shadPS4/blob/main/src/shader_recompiler/backend/spirv/emit_spirv.cpp).
  The latter corroborates the mapping; no implementation was copied from it.

P2 is covered by a synchronous sink that reads both colour and D16 guest target
memory inside **every LABEL callback**. A reference run ends a submit after
every draw, forcing target publication independently of LABEL handling. The
original unsplit replay compares each LABEL-time target hash against that
reference. Moving publication after LABEL but before SubmitComplete changes
the memory seen by this sink. The synthetic killed-fragment test uses the same
checker and also asserts actual colour/depth pixels. These checks are authored
but their GPU execution still needs the commands below.

### What the saved buffer generations establish

Private source directory:
`/private/tmp/t5-setup-r4-s24/runs/setup-r4`.
No command bytes, shaders, images, or binaries from it were added to git.

| Submit | Root | Advertised bytes / dwords | Admission FNV-1a64 | Consumed FNV-1a64 | Fault offset |
| --- | --- | --- | --- | --- | --- |
| 522 | 5 | 2680 / 670 | c0877c3ecba7a520 | c0877c3ecba7a520 | 2676 |
| 523 | 11 | 2680 / 670 | dec03d2ed7ca2f69 | 0505da5902907bff | 2676 |

Both are root IBs at VA `0x1000100900`, kind 0, depth 0. A bounded walk of
each **admission** copy already ends at the ordinary type-3 NOP at dword 669,
with one required body dword and zero available. The final 80 bytes are
identical between admission, consumed and fault-time reread, for each fault.
The two admissions differ in only five dwords, all earlier than that tail.
The whole-buffer reread hashes differ, so the entire allocation is not stable;
those hash differences do not prove an overwrite of this tail. The recorded
runtime label-write provenance has no write covering the truncated header or
its absent body. Submit 523 does patch the early timestamp payload at byte 32;
that accounts for its admission/consumed hash change, not this terminal fault.

`gpu-captures.json`, `gpu-ib-decoded.txt` and `opgpu-ibs/captures.jsonl` show
reuse of the same VA with different lengths in one submit:

- submit 522: roots 5/11/17 have lengths 2680/5320/5320 bytes;
- submit 523: roots 5/11/17 have lengths 5320/2680/6304 bytes;
- earlier submissions used this VA with lengths including 2192 and 2680 bytes.

Unfortunately, all those ordinary capture records have `file:null` and zero
recovered bytes: the earlier file budget was exhausted. Only the faulting
short descriptors have complete admission/consumed/reread copies. Neither the
longer same-submit bytes nor the preceding complete short generation can be
reconstructed from the saved metadata. The evidence supports a buffer/length
generation mismatch as a hypothesis; it does **not** establish which producer
write caused it, or whether acquisition caught an unfinished generation.
The earlier timestamp-header corruption diagnosis must not be reused as a
proven explanation for this different fault.

Size and traversal checks: `gc.c` masks the public 20-bit IB_SIZE field and
forwards that dword count unchanged; `gc_exec.c` and the protocol do not add or
subtract one. The walker reads exactly four bytes per advertised dword. This
fault's root kind is `INDIRECT_BUFFER`, so CONST-engine handling and chained
IB traversal do not explain its descriptor length. The ordinary NOP asks for
one body dword with COUNT=0. Adding one to *every* IB size or consuming a body
from the next submitted root would violate the public packet convention and
has no supporting measurement.

The new ignored CPU regression
`private_setup_r4_truncated_nop_precedes_execution_and_context_recovers`
loads both admissions and consumed copies from the explicit external directory,
reproduces the same terminal fault, verifies Error with no successful completion,
and then successfully submits valid authored PM4 on that same context.

For the next S24 run, capture now retains up to 256 prior root acquisitions
within a 16-MiB history, in addition to the current bounded acquisition.
On a fault it saves up to eight preceding same-context/same-VA acquisitions
and every current same-VA descriptor, including different lengths, in mode-0600
`fault-NN-generation-MMM.bin` files and `fault-NN-generations.jsonl`.
This is opt-in diagnostic evidence only; these copies never replace execution
input. A synthetic regression proves that an earlier valid short generation,
a later malformed short descriptor, and the later full-length descriptor all
survive the ordinary file-budget exhaustion separately. History count/byte
limits and reset are also checked. This adds evidence collection, **not a
claimed fix for the unresolved malformed-admission cause**.

### NOP past the IB end — OPEN

No retail measurement establishes how an ordinary type-3 NOP ending beyond its
IB executes. Round 10 accepts bounded IB exhaustion as **ASSUMED**, on the
owner's 2026-10-27 decision and the S24 r9 submit-541 evidence (entry/admission/
host all 670 dwords; ShellUI's own submission). The hardware question remains
**OPEN**. The following source audit was recorded before that acceptance:

- Local `~/src/orbis-ports/mesa-ps4` at
  `fbae286fd75643f0ee99bfcd7d102f675cfd6996`,
  `src/amd/common/ac_orbis_drm.c`, `orbis_pad_ib`: uses an exact-sized NOP
  when at least two dwords remain, and type-2 padding for a one-dword hole.
  Its flattener's handling of reserved-space NOPs is a software transformation
  before submission, not evidence of a CP overrun rule.
- Local `src/gallium/winsys/amdgpu/drm/amdgpu_cs.cpp`,
  `amdgpu_pad_gfx_compute_ib`: sizes the complete variable-length NOP to the
  remaining padding. The special header-only `PKT3_NOP_PAD` is a different
  encoding from an ordinary COUNT=0 NOP. The
  [upstream amdgpu source](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/gallium/winsys/amdgpu/drm/amdgpu_cs.cpp)
  documents that distinction as well.
- `ps4-mesa-docs/docs/HANDOFF.md`, “What was fixed today”, records the port's
  tail-padding defect. It does not supply a controlled retail test of this
  ordinary NOP case.

Console probe to settle this when available: submit authored streams containing
an initial progress label, then an ordinary COUNT=0 NOP at the final advertised
dword; compare with a complete two-dword NOP, type-2 padding, and the special
header-only NOP. Put a separate body word and a sentinel WRITE_DATA *outside*
the advertised extent in mapped guard storage. Use an independent next root
with a completion label and a bounded watchdog. Check whether the next root
completes, whether the out-of-range sentinel executes, the returned fault/reset
state, and whether a subsequent valid submit/flip succeeds. Repeat with a
non-NOP truncated packet as a negative control, and separately vary declared
length by one dword. Record console/firmware, exact authored inputs and results.
The authored payload and its local build validation are recorded in
[the probe case matrix](../../tests/experiments/t5_ib_nop_tail.md). No such probe
has been run; valid-flip/reset recovery still needs a separate own-VideoOut
probe. No Sony kernel access is needed.

### Why black frames persist in this run

This is **not** a terminal ctx-2 fault in the runtime or kernel transport.
`trace.txt` records Error becoming `EINVAL` at the two GC ioctl returns
(lines 914601 and 978381), then submit 524 executing and completing normally
(lines 987425–987426). Backend shutdown reports 3343 submits, 3140 executed
draws and exactly two errors. `deci.txt` repeatedly reports “GnmCompositor Reset
Sequence Start”, “GnmCompositor set reset flag” and “Game Close detected”.
The later draw inventory is dominated by a three-vertex colour pass; textured
draws stop at 54. Taken together, the black frames are consistent with the
guest's reset/close loop replacing the UI, rather than a runtime context being
left dead. The logs do not establish which guest reset condition owns that
loop, so a fix for that guest behavior is not claimed.

`Runtime::submit` keeps mappings/register state after a fault, flushes the
completed prefix, reports Error and emits no SubmitComplete for failed work.
A later valid submit establishes a fresh successful display dependency.
The new default display regression checks Error, refusal of a flip depending
on the failed submit, then SubmitComplete and FlipDone for a new submit on the
same context. The ignored `setup_gpu_fault_then_valid_draw_and_flip_recovers`
regression additionally renders visible guest target pixels between the fault
and recovered flip. No labels, successful completion, or display dependencies are
fabricated to recover the guest. No retail reset-policy claim is made.

### Validation and exact reruns

Final validation: the default runtime release suite passes (108 passed,
55 ignored), including the new capture-history and display-recovery regressions.
The private round-4 CPU fault/recovery test, private setup layout audit and
private vertex-memory audit pass.
The new GPU test was attempted and stopped at Vulkan instance creation with
`ERROR_INCOMPATIBLE_DRIVER`. All GPU test code builds. Metal pixels and the
private LABEL checker remain unvalidated in this sandbox. `cargo fmt --check`
and `git diff --check` pass. Logs are under `/private/tmp/t5-setup-r5-*.log`.

From this worktree, run the private CPU evidence regression:

```sh
OPGPU_SETUP_R4_DIR=/private/tmp/t5-setup-r4-s24/runs/setup-r4/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_setup_r4_truncated_nop_precedes_execution_and_context_recovers \
  -- --ignored --exact --nocapture
```

Exact GPU commands, on the host with working Metal/MoltenVK:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_depth_before_shader_gpu_killed_fragments_and_label_ordering \
  -- --ignored --exact --test-threads=1 --nocapture
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_texture_buffer_descriptor_gpu_ignores_padding \
  -- --ignored --exact --test-threads=1 --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_submissions_gpu_check_admission_and_label_ordering \
  -- --ignored --exact --test-threads=1 --nocapture
OPGPU_SETUP_LAYOUTS_DIR=/private/tmp/t5-setup-layouts-s24/runs/setup-layouts/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_ -- --ignored --test-threads=1 --nocapture
```

The last command includes the three new GPU regressions (descriptor discovery,
killed-fragment depth and fault-to-render/flip recovery), private replay and the
previous setup tests. Build the diagnostic backend with
`RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu`,
and keep the next live run's frames/captures under `/private/tmp`.

No commit, push, bead closure, architecture/ADR edit, or protected-path change
was made. Beads storage is unavailable here: `bd prime`/`bd show op-xe1.12`
report `openat LOCK: operation not permitted`, so issue notes could not be updated.


## Round 6: padded-descriptor GPU fault 0x100

**Root cause established without Sony data:** `0x100` is the recompiler's
existing `Fault::Interp`, not an undefined shader bit. The runtime diagnostic
listed only image faults and Memory, so it printed an empty name list for
this interpolation fault.

The new round-5 authored fixture widened PS user data from two SGPRs (a pointer)
to four SGPRs (a V#). `launch::pixel` consequently places PrimMask in `s4`
instead of `s2`. The fixture inherited `s_mov_b32 m0,s2` from the pointer-loading
shader; `s2` now holds `num_records = 48`. Thus M0 is 48 even with padding zero.
The production graphics interpolation ABI supports its explicit parameter
coefficient layout with M0 zero and correctly reports Interp otherwise.
This was an invalid test shader launch, not an additional padded-address bug.

The fix changes the fixture's initialization to `s_mov_b32 m0,s4`, before the
scalar buffer loads overwrite `s[0:11]`. The pointer fixture still uses `s2`.
No interpolation guard, V# limit, address mask, or memory permission check was
relaxed. The GPU pixel comparison now uses the ordinary pointer-loading fixture
as its independent reference and checks buffer padding 0, 0x70 and 0xff.

Why the earlier checks missed it: texture discovery tracks scalar values needed
for T#/S# resolution, without executing VINTRP. SPIR-V validation verifies a legal
module, not the runtime M0 value. The original new fixture's CPU check did not
execute its pixel shader. The added CPU execution regression now:

- obtains the actual launch and asserts PrimMask is in `s4`;
- interprets the real shader prefix through both scalar buffer loads;
- verifies its loaded T#/S# words and M0 zero for all three padding values;
- restores the old instruction as a negative control and reproduces M0 48;
- executes the complete pixel shader, including interpolation and sampling,
  comparing its probe coordinates and colours with the pointer fixture.

A second ignored GPU regression restores the old instruction and requires the
exact named `graphics shader fault mask 0x100 ["Interp"]` error. It also checks
that the refused draw preserves target bytes and emits neither LABEL nor
SubmitComplete. The GPU command below runs both the repaired comparison and
this negative control.

The runtime now uses the recompiler's complete `Fault::ALL` catalogue, including
all non-image faults, and includes runtime refusal names in combined masks.
Every set unassigned bit gets an explicit `Unknown(0x...)` entry. A default
unit test checks each defined mapping, disjoint masks, every single-bit input,
combined masks, and all 32 bits set.

| Mask | Name |
| --- | --- |
| 0x1 | DivScale |
| 0x2 | DivFmas |
| 0x4 | NoSubroutine |
| 0x8 | BadReturn |
| 0x10 | Memory |
| 0x20 | Resource |
| 0x40 | Format |
| 0x80 | Wave |
| 0x100 | Interp |
| 0x800 | ImageDescriptor |
| 0x1000 | ImageQuad |
| 0x2000 | ImageCoordinate |
| 0x4000 | ImageLod |
| 0x10000000 | UndefinedScalarOob |
| 0x20000000 | ResidentFeedback |
| 0x40000000 | LaneDescriptor |
| 0x80000000 | NonfinitePosition |

Bits 9, 10 and 15–27 have no defined production status meaning and are reported
individually by numeric mask as Unknown. The compute test ABI uses some reserved
positions for its own instrumentation; that does not give them production
runtime meanings.

Validation: the default release runtime suite passes (110 passed, 56 ignored),
including the full CPU fixture execution and all-bit diagnostic regression.
The general recompiler suite reaches GPU-dependent buffer-format tests and
stops with `ERROR_INCOMPATIBLE_DRIVER`; a separate CPU run passes both library
tests and all seven named-refusal tests. The focused
GPU rerun stops at the same Vulkan instance-creation error, so corrected Metal
pixels are not claimed. No S24 output was read and no console run was started.

Exact Metal command for both descriptor GPU regressions:

```sh
RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/runtime/Cargo.toml \
  --test draws setup_texture_buffer_descriptor_gpu_ \
  -- --ignored --test-threads=1 --nocapture
```

No commit, push, bead closure, protected-path edit or Sony data was added.
Beads remains unavailable because opening its database lock is denied by the
filesystem sandbox. Full logs stay under `/private/tmp/t5-setup-r6-*.log`.
