# T5: compute vertex exports and merged render passes

Research and proposed chapter 09 amendment text, 2026-10-28, op-xe1.17.
The supervisor owns the architecture amendment. These mechanisms stay inside the
existing Vulkan backend and submit protocol; they introduce no service, transport,
renderer or guest-visible format.

## Compute vertex pre-pass

The direct graphics wrapper executes a guest VS for the coefficient corners needed
to reproduce GCN VINTRP P1/P2, rather than replacing those operations with completed
host interpolation. Large draws repeat substantial guest work. The pre-pass runs
the same translated guest VS once per expanded vertex invocation and stores its
position and parameter exports in a private per-draw buffer. The graphics wrapper
loads those records and retains the existing corner selection, provoking vertex,
clip conversion and interpolation arithmetic. This changes where exports are
computed, not the guest interpolation expression.

Production selects this path when the shader has PS inputs and the admitted draw
has at least 4096 vertices; the selection is bounded above by 262144, expanded
output by 64 MiB, and dispatch by core Vulkan limits. A diagnostic control forces
small public fixtures onto the same path. Each compute workgroup has 64 invocations;
padded invocations exit before executing the guest. Index expansion and guest
vertex IDs are shared with the direct wrapper. A record contains position plus
16 bytes per required parameter slot. Push-constant words 36 and 56 carry the
expanded count and private output address within the existing internal 96-byte ABI.

The authored SPIR-V stores exports as float-to-u32 bitcasts and loads them using
the reverse bitcast; it performs no numeric conversion or extra rounding. The
argument for exactness is deterministic guest execution over the same input
snapshot, followed by preservation of export bits and the unchanged interpolation
wrapper. Guest graphics stores remain unsupported, so reduced repeated VS execution
cannot suppress guest stores. This argument depends on compute and vertex compiler
paths generating equivalent guest arithmetic. Current GPU differential gates
compare final guest bytes, faults and events; their name includes "bits", but they
do not directly compare raw export-buffer floating-point bits. That distinction
remains a validation limit. A direct export-buffer oracle over signed zero,
denormals, infinities, NaNs and cancellation would strengthen that evidence.

Host/device and compute-to-graphics barriers surround the dispatch. Records are
initialized even when guest execution faults, so speculative graphics reads safe
private data. The per-draw status still suppresses attachment publication. Prefix
recovery reuses retained input/launch data, reruns the required pre-passes, restores
the original attachment LOAD baseline, and publishes only the successful prefix.
Neither a pre-pass nor its export buffer can release a label independently.

Implementation: `graphics/runtime/src/shader_vertex.rs`, `shader.rs`, `draw.rs`;
`graphics/vulkan/src/lib.rs`, `pipeline.rs`, `batch.rs`. CPU checks inspect the
emitted ABI and SPIR-V. The public differential covers P1/P2, perspective/linear
interpolation, provoking corners, refusal and fault-prefix recovery. Compute cache
hits and graphics cache hits have separate counters; the measured sequence still
requires zero new pipelines of either kind.

## Render-pass merging

Resident draws previously switched between two private attachment images and
opened a pass per draw. Compatible adjacent draws now render in order in one
pass, avoiding intermediate attachment copies and repeated pass setup. The planner
requires per-draw private launch storage, equal width/height, the same depth image,
and the exact alternating source/destination attachment identities. Each graphics
draw still binds its own pipeline, descriptors, viewport and push constants.
The group targets its final committed image; any initial attachment copy is
performed before the pass. Blending and depth operations retain draw order.

The planner first proves redundant heap writes using exact byte comparison or
known zero fills. Only such writes can be omitted across a group. A real heap
change, attachment LOAD, changed depth image/extent, or legacy shared launch/status
storage ends adjacency. Status, SGPR, feedback and expanded-index storage are
private per draw. Texture expansion and vertex pre-passes may move before a group
because their inputs are immutable for that command interval; neither reads the
intermediate private render target. Guest feedback still triggers the existing
publication/retry boundary instead of observing speculative target contents.

A merged speculative pass may execute a bad suffix in private images. No imported
store executes if any relevant status is bad. Recovery reconstructs the command
prefix, including LOADs and actual heap writes, computes redundancy and render
groups again for that prefix, and chooses that prefix's final attachment image.
Truncating the original final group/image would be incorrect for alternating
attachments. Original input snapshots and retained resources remain alive through
all replay fences. Uncertain completion takes the existing fail-stop path.

Implementation: `redundant_writes`, `compatible_draws`, `render_groups`,
`backup_ranges` and `run_batch` in `graphics/vulkan/src/batch.rs`. CPU planner
checks cover heap changes, depth and legacy boundaries and prefix reconstruction.
The resident GPU regression checks one pass/two draws/no attachment copies plus
refusal, fault, rollback and EOP behavior. The pre-pass differential also checks
that the new path adds no fence waits.

## Required Metal gates after the review fixes

Run from this worktree on the supported Apple Silicon GPU host, with fresh logs.
The worker cannot initialize Metal. An unsupported import platform is a clean skip;
on the admitted platform, every startup probe and import differential must pass.
Do not treat an unsupported report as import evidence for an Apple Silicon merge.

```sh
# All four ignored Vulkan gates: surface transforms, exact component expansion,
# required production alias probe, and bounded view churn with real GPU fences.
env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/vulkan/Cargo.toml --lib \
  -- --ignored --test-threads=1 --nocapture

# Five import differential gates, including fault-prefix/label/backing changes.
env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/runtime/Cargo.toml --test draws host_import::private_host_import_ \
  -- --ignored --test-threads=1 --nocapture

# All public renderer gates, including the new refused depth handoff/index read,
# compute pre-pass differential, and merged resident-pass recovery.
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/runtime/Cargo.toml --test draws \
  -- --ignored --skip private_ --test-threads=1 --nocapture

# Existing recompiler GPU differential suites.
env RUSTC_WRAPPER= cargo test --offline --release \
  --manifest-path graphics/gcn-spirv/Cargo.toml \
  --test calls --test buffer_rules --test buffer_formats --test differential --test float_cases \
  -- --test-threads=1 --nocapture
```

If VK_LAYER_KHRONOS_validation is installed on that host, repeat the Vulkan gates
and import differentials with `VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`.
Require no validation errors, especially VUID-VkMemoryAllocateInfo-pNext-02806.
Validation logging must be inspected; the loader's stderr alone is not an assertion
that every validation diagnostic fails a Rust test. Do not time validation-enabled
runs as performance evidence.

Then run the existing ordered sequence using an external list containing the
untimed prefix and consecutive 563/564 captures. Preserve all fidelity assertions,
zero compilation and per-role import-use requirements. Run these three commands
with the same OPGPU_SEQUENCE_LIST, once for copy, once for import, and once for
import timestamps. The shell environment must identify the private list; capture
bytes and derived shaders remain outside git.

```sh
env RUSTC_WRAPPER= OPGPU_SEQUENCE_SHARED_RAM=1 OPGPU_DISABLE_HOST_IMPORT=1 \
  OPGPU_SEQUENCE_WINDOWS=5 cargo test --offline --release \
  --manifest-path graphics/runtime/Cargo.toml --test draws private_ordered_submit_benchmark \
  -- --ignored --exact --test-threads=1 --nocapture

env -u OPGPU_DISABLE_HOST_IMPORT RUSTC_WRAPPER= OPGPU_SEQUENCE_SHARED_RAM=1 \
  OPGPU_SEQUENCE_REQUIRE_HOST_IMPORT=1 OPGPU_SEQUENCE_WINDOWS=5 \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_ordered_submit_benchmark \
  -- --ignored --exact --test-threads=1 --nocapture

env -u OPGPU_DISABLE_HOST_IMPORT RUSTC_WRAPPER= OPGPU_SEQUENCE_SHARED_RAM=1 \
  OPGPU_SEQUENCE_REQUIRE_HOST_IMPORT=1 OPGPU_SEQUENCE_WINDOWS=1 OPGPU_GPU_TIMESTAMPS=1 \
  cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_ordered_submit_benchmark \
  -- --ignored --exact --test-threads=1 --nocapture
```

Unset any inherited audit, tracked-memory, CPU-tiling, timestamp or diagnostic-mode
controls for the throughput comparison; use the normal production mode. Interpret
graphics_hits against executed draws and compute_hits separately. The shared-alias
contract and explicit ASSUMED retail early-visibility limit are in
[t5-host-import.md](t5-host-import.md).
