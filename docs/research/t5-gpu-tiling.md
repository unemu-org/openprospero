# GPU surface transfers (op-xe1.17)

2026-10-27. Design and measurement plan; implementation measurements follow below.

R6 submit 564 spends 228 ms in CPU surface transforms, another 122 ms refreshing
RAM, and 130 ms in other CPU work. The depth handoff removes one redundant
transform but leaves the fundamental image -> CPU linear bytes -> CPU tiled
bytes -> GPU image cycle. The next implementation moves the permutation and
native-image expansion into the existing Vulkan command stream.

This follows [ADR-010](../adr/ADR-010-minimum-moving-parts.md)'s preference for existing mechanisms:
one Vulkan renderer, its existing compute-capable graphics queue, buffer heap,
command batches, fences and fault-prefix recovery. There is no new process,
protocol, persistent resource service or native Metal renderer. It preserves
[chapter 09](../architecture/09-graphics.md)'s MAP-only guest addressing and
faithful EOP/label publication. No architecture or ADR file is changed.

## Transfer representation

`opgpu-tiling::Layout` remains the admission authority and CPU oracle. A numeric
transfer plan describes the admitted GFX7 linear, 1D thin and 2D thin geometry,
micro permutation, pipe/bank XORs, split planes, padded extent and cropped copy
extent. Compute operates on raw bits in storage buffers, then existing Vulkan
buffer/image copies move those bits to/from colour or depth/stencil images.
This avoids storage-image format restrictions and float round trips for UNORM,
D16 and stencil bytes. Scratch buffers remain GPU-side; a linear image is never
read into a CPU vector merely to tile it.

Packed 8/16-bit transfers assign each destination word a single writer, including
cropped/odd rows. Padding retains its original guest bytes. All lengths and MAP
permissions are checked on the host before recording; shader addressing cannot
enlarge an admitted mapping. CPU image conversion remains the explicit fallback
for profiles without a proven exact compute conversion. The common UNORM8
expansion uses software-derived float-bit lookup values, preserving the exact
sampler's software-unit bit identity.

Colour/depth LOAD records a detile dispatch before the image copy. Publication
records image copy and tile dispatch before the existing fence. Only the tiled
guest bytes and changed-page metadata reach the CPU; changed bytes are merged
with current guest RAM under the existing CPU-write/publication rules. CPU code,
IB, texture and buffer aliases still force materialization before consumption.
Labels, waits, barriers, faults and completion retain their existing boundaries.
Failed speculative draws recover their validated prefix before any guest store;
compute resource owners survive both the original fence and recovery fence.

## Host-memory import evaluation

MoltenVK documents `VK_EXT_external_memory_host` support, but support must be
queried on the installed device. Vulkan requires pointer and allocation size
multiples of `minImportedHostPointerAlignment`, compatible memory type bits,
and retention of the imported allocation until GPU use and memory destruction
finish. Vhost RAM consists of potentially fragmented/overlapping MAP_SHARED
mappings whose replacement must remain synchronized. An extension name alone
does not establish that a file-backed vhost region can safely be imported.
The implementation will report the actual capability/alignment and evaluate a
small shared-mapping import. The checked mirror/copy path remains available;
no transient guest pointer will be cached without an owning mapping lifetime.

Primary references: [MoltenVK runtime guide](https://github.com/KhronosGroup/MoltenVK/blob/main/Docs/MoltenVK_Runtime_UserGuide.md),
[Vulkan host external memory](https://docs.vulkan.org/spec/latest/chapters/memory.html#memory-external-host-memory),
and the repository's AddrLib-checked `graphics/tiling/src/layout.rs`.

## Validation and measurement

Differential compute tests compare raw tile and detile output with CPU Layout
for every admitted slot, element size, micro order and macro geometry, including
split depth planes, odd/cropped dimensions, padding and multiple slices. Native
conversion tests compare exact float/integer bits with the software texture unit.
The existing public GPU gates retain their bit-equality and label-time full-target
checks. The sequence comparison uses committed R6 as baseline, normal throughput
for submits 563/564 and one timestamp pass; compute time and CPU copy/refresh/
publication time are separate. Targets are <5 ms of GPU surface transforms and
well below 400 ms total on 564; these are acceptance targets, not measured claims.
