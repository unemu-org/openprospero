# Metal pipeline timing

`metal_pipeline_timing.m` is a standalone macOS diagnostic, outside all product
builds. It reads two MoltenVK MSL dumps (or two separately linked metallibs),
times library creation and function retrieval for each stage, then times their
linked render pipeline. It creates no command queue or draw. Normal mode needs
access to a Metal device; `--help` and `--describe` do not contact Metal.

Build the tool with the ordinary Xcode toolchain; put its binary outside git:

```sh
xcrun clang -Wall -Wextra -Werror -fobjc-arc \
  -framework Foundation -framework Metal tests/tools/metal_pipeline_timing.m \
  -o /private/tmp/metal_pipeline_timing
/private/tmp/metal_pipeline_timing --help
```

Choose the **paired** vertex and fragment files from a MoltenVK dump directory.
Its `pipeline-*.txt` files associate VS/FS hashes with `shader-vs-HASH.metal`
and `shader-fs-HASH.metal`. Do not pair arbitrary modules by size. The following
also works with the existing CPU audit's paired module 04/05 files:

```sh
VS=/private/tmp/t5-metal-stages-final/module-04.metal
FS=/private/tmp/t5-metal-stages-final/module-05.metal
/private/tmp/metal_pipeline_timing source "$VS" "$FS" --describe
/private/tmp/metal_pipeline_timing source "$VS" "$FS" \
  --math safe --language 3.0 --blend off --depth none \
  > /private/tmp/t5-metal-source-timing.jsonl
```

The fixed descriptor matches `graphics/vulkan/src/lib.rs`: one BGRA8Unorm colour
attachment, one sample, triangle topology and no vertex attributes. Use
`--depth d16` for its optional D16Unorm depth attachment. No stencil attachment
is used. `--blend alpha` selects source-alpha / one-minus-source-alpha RGB and
one / one-minus-source-alpha alpha; `--blend alpha-src` also multiplies source
alpha. `--write-mask 0..15` takes **Vulkan RGBA bit order**, converted to Metal's
order. Depth test/write/compare, viewport and cull state are separate Metal
encoder/depth-state settings and do not belong in this render pipeline descriptor.

Default entry points are `main0`; override with `--vertex-entry` and
`--fragment-entry` when a dump uses different names. Required function constants
produce an explicit error. Math defaults to safe/precise, optimization remains
Metal's default, invariance is off. `--math relaxed|fast`, `--language 3.1|3.2`
and `--invariant` permit matching other dump configurations. These flags affect
only this diagnostic. MoltenVK's actual per-shader choices can be inspected in
a **separate** replay with `MVK_CONFIG_DEBUG=1`; it logs math mode, floating-point
functions and invariance, as well as shader contents. Keep that log private.
See [MoltenVK 1.4.2 compile options](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKShaderModule.mm#L602)
and [option selection](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKDevice.mm#L4587).

For the precompiled path, use the installed offline toolchain (the supervisor's
current installation is below). Compile each stage **separately**, since both
dumps normally export `main0`. Match language/math/invariance settings in both
paths. These commands use safe math, no invariance:

```sh
M=/private/var/run/com.apple.security.cryptexd/mnt/com.apple.MobileAsset.MetalToolchain-v27.1.266.1.tsAkYX/Metal.xctoolchain/usr/bin/metal
ML="${M%/metal}/metallib"
mkdir -p /private/tmp/t5-metal-timing-modules
/usr/bin/time -p "$M" -c "$VS" -o /private/tmp/t5-timing-vs.air \
  -std=metal3.0 -fno-fast-math -ftime-report \
  -fmodules-cache-path=/private/tmp/t5-metal-timing-modules \
  2> /private/tmp/t5-timing-vs-frontend.txt
/usr/bin/time -p "$M" -c "$FS" -o /private/tmp/t5-timing-fs.air \
  -std=metal3.0 -fno-fast-math -ftime-report \
  -fmodules-cache-path=/private/tmp/t5-metal-timing-modules \
  2> /private/tmp/t5-timing-fs-frontend.txt
/usr/bin/time -p "$ML" /private/tmp/t5-timing-vs.air -o /private/tmp/t5-timing-vs.metallib
/usr/bin/time -p "$ML" /private/tmp/t5-timing-fs.air -o /private/tmp/t5-timing-fs.metallib
/private/tmp/metal_pipeline_timing metallib \
  /private/tmp/t5-timing-vs.metallib /private/tmp/t5-timing-fs.metallib \
  --blend off --depth none > /private/tmp/t5-metal-metallib-timing.jsonl
```

JSONL flushes a `begin` before each API call and an `end` with microseconds,
success and any diagnostic after it. A hang/error therefore retains earlier
measurements. `summary` reports each stage's library/function time and the
**linked pair's** pipeline time; pipeline time cannot be attributed to one stage.
File reads and metallib copies are excluded from Metal API intervals. Library,
function and pipeline calls may perform lazy work, so these are API boundaries,
not a guarantee that each Apple compiler pass runs in a particular boundary.
The metallib path removes source parsing/optimization from the timed calls; a
metallib is not a precompiled device-specific render pipeline or binary archive.
OS/compiler caches can warm between processes. Record source-first and
metallib-first runs; do not infer backend time solely by subtracting unrelated
wall times. The tool does not purge caches or bypass the MoltenVK persistence
policy. All source, AIR, metallib and logs derived from private evidence stay
outside git.

## MoltenVK measurements in the r10 gate

Use immediate activity logging, **style 1**, not device-lifetime style 2. Info
logging is level 3. Trace style 6 brackets Vulkan calls with thread IDs and
durations, making the measurements inside each `vkCreateGraphicsPipelines`
call easy to group with the following `opgpu: phase=pipeline_compile` ordinal
and shader fingerprints. The existing profiler joins those fingerprints to
dumped modules; it does not split pair time into fabricated stage times.
The enum values were checked against the installed `mvk_private_api.h` and
[MoltenVK configuration documentation](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/Docs/MoltenVK_Configuration_Parameters.md).

```sh
mkdir -p /private/tmp/t5-metal-stages-native-msl
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
MVK_CONFIG_LOG_LEVEL=3 MVK_CONFIG_PERFORMANCE_TRACKING=1 \
MVK_CONFIG_ACTIVITY_PERFORMANCE_LOGGING_STYLE=1 \
MVK_CONFIG_TRACE_VULKAN_CALLS=6 \
MVK_CONFIG_SHADER_DUMP_DIR=/private/tmp/t5-metal-stages-native-msl \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-metal-stages-native-564.log 2>&1

python3 tests/orbis/opgpu_pipeline_profile.py \
  /private/tmp/t5-metal-stages-native-564.log /private/tmp/t5-metal-stages-native-msl \
  > /private/tmp/t5-metal-stages-native-564-profile.json
rg 'Convert SPIR-V|Compile MSL|Retrieve a MTLFunction|Specialize a retrieved|Compile MTLFunctions|phase=pipeline_compile|vkCreateGraphicsPipelines' \
  /private/tmp/t5-metal-stages-native-564.log
```

Read each activity's **latest** duration, not its running average or maximum.
The relevant activities are conversion to MSL, compilation into MTLLibrary,
function retrieval/specialization, and compilation of MTLFunctions into a
pipeline. They time separate operations, not one cumulative counter to add
repeatedly. See the [activity labels and immediate logging implementation](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKDevice.mm#L4343).
There can be fewer library events than stages because MoltenVK may reuse a
library. Do not assume alternating VS/FS lines without the call brackets and
module dump/log association. Use fresh dump/log paths for another run. Keep
failed timing gates; removing the budget for a separate warm diagnostic does
not change the gate or the completion/fault assertions.

Correctness commands for the supervisor (these require a GPU):

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture

env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test calls --test buffer_rules --test buffer_formats --test differential --test float_cases \
  -- --test-threads=1 --nocapture
```

The r9/r11 and setup-layout/text private replay commands remain in
[the hybrid texture research note](../../docs/research/t5-hybrid-textures.md#validation-and-exact-gpu-gates);
their no-fault, pixel, label, interrupt and feedback assertions are unchanged.
