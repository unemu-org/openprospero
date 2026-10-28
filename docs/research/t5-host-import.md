# T5: retained imports of shared guest RAM

Design, 2026-10-27, op-xe1.17. Baseline c93df87. Proposed chapter 09 / ADR-010
amendment; those documents are not changed here.

The r7 probe establishes that this MoltenVK device can import a MAP_SHARED file
mapping with a 16 KiB alignment, HOST_VISIBLE | HOST_COHERENT memory and a buffer
device address. The sequence benchmark still spends 100 ms refreshing mirrors,
55 ms staging and 46 ms writing back on submit 564. Import the existing vhost
RAM backing rather than introduce another RAM service, protocol or renderer.
This follows ADR-010's one mechanism per boundary and chapter 09's Vulkan backend
and S11 MAP-table address authority.

## Ownership and admission

The transport retains an owned shared-file descriptor with each memory-table
region. An optional Backing capability describes a checked, contiguous file
range, with an owning descriptor, offset and region extent. Vulkan creates and
retains its own MAP_SHARED alias; no safe API accepts a naked host pointer or a
borrowed mapping with an unverifiable lifetime. Imports are bounded aligned
windows, cached by descriptor ownership and window offset. Buffer destruction
and vkFreeMemory precede munmap; the file outlives all three. Replacing the vhost
memory table therefore cannot invalidate an in-flight buffer. Descriptor-number
reuse cannot reuse an old import.

Each use is resolved through the current MAP table and current physical backing.
Importing a whole window grants no additional guest permission. Page coverage,
READ checks, aliases, fault status and feedback handling remain mandatory. A
range crossing an unsupported or unalignable import falls back to the checked
mirror. Fragmented MAPs use translation metadata as described in the r8d update.
Import selection and bytes bypassing each CPU copy are counted. Replay uses shared-file RAM for both controls, so it exercises this
capability rather than benchmarking private Vec allocations.

## Ordering and publication

Host import is restricted to the platform contract below. HOST_VISIBLE |
HOST_COHERENT is an additional memory-type requirement; those Vulkan flags alone
do not establish coherence for the separately mapped guest alias. CPU writes
must complete before submission. Explicit host/device dependencies and a completed
GPU fence precede every label release, flip, readback and submit completion.

Rendering uses private images. At a publication boundary the runtime revalidates
MAP permissions, backing identity and command-snapshot overlap. The draw command
buffer includes a compute publication pass, predicated on all relevant draw fault
statuses being clear. GPU barriers order the status reads and target stores.
The runtime waits for that command buffer before releasing the scalar label.
If a status is bad, no speculative attachment stores execute. Valid-prefix replay
reconstructs the private result from retained LOAD/upload commands, then publishes
only the valid prefix. Exceptional publication may use another synchronous command
buffer or the checked CPU fallback. Held depth can be published at the start of
the next draw command buffer because its producer has already completed validation.

**ASSUMED retail early-visibility contract (not console-validated):** a releasing
EOP label with the appropriate cache completion is the guest's synchronization
point for preceding render-target writes. We require those bytes to be visible
when the CPU observes that label. We have no clean-room evidence that retail
keeps every render-target byte invisible before the label, nor a proof that
retail always permits our exact earlier publication timing. Earlier runtime
behavior is not evidence of a GCN guarantee. For a guest that waits for the
releasing label before reading a target, early bytes cannot affect its result:
its first synchronized read sees the completed result in either implementation.
A guest polling target bytes before that synchronization could distinguish the
timing; its retail contract remains unestablished. This is an explicit assumption,
not a universal claim that every retail-correct guest must wait on that label.

The console probe that would settle this uses an authored PS4 11.00 application:
initialize a linear target with sentinels; render a known replacement; insert a
long independent workload before the releasing EOP/cache-flush label; have a CPU
thread record target words and the label using the applicable cache policy and
acquire observation. Repeat over CPU-cacheable and uncached GPU-visible mappings,
linear and tiled targets, colour and depth, and relevant EOP cache actions. Log
whether changed target words appear while the label is old and whether all final
bytes are visible after acquire. A pre-label observation disproves an invisibility
guarantee for that configuration; absence in a finite run does not prove one.
A complete negative guarantee would still require an ABI/documentation basis.
No retail Sony kernel analysis is involved. The supervisor must retain this
ASSUMED qualification when amending chapter 09.

## Supported shared-alias platform contract

Startup admits imports only on macOS aarch64, with Vulkan driverID MOLTENVK,
Apple vendor ID 0x106b and INTEGRATED_GPU device type. Missing identification fails
closed to mirrors, including Intel Macs, discrete GPUs and non-MoltenVK drivers.
External-host importability, pointer alignment and compatible HOST_VISIBLE |
HOST_COHERENT memory remain required. Allocation pNext contains the host pointer
and DEVICE_ADDRESS flags, with no MemoryDedicatedAllocateInfo
(VUID-VkMemoryAllocateInfo-pNext-02806).

MoltenVK v1.4.2's [MVKDeviceMemory implementation](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKDeviceMemory.mm)
retains imported host storage and wraps it using newBufferWithBytesNoCopy;
its [coherence predicate](https://github.com/KhronosGroup/MoltenVK/blob/v1.4.2/MoltenVK/MoltenVK/GPUObjects/MVKDeviceMemory.h)
identifies MTLStorageModeShared as host coherent. Apple documents
[shared storage](https://developer.apple.com/documentation/metal/mtlstoragemode/shared)
as CPU/GPU access to system memory, requiring completion before the other
processor accesses it. Its [Apple GPU storage guidance](https://developer.apple.com/documentation/metal/choosing-a-resource-storage-mode-for-apple-gpus)
describes unified memory. Our platform inference is that two MAP_SHARED aliases
of the same retained file pages access that same physical storage, including the
shared MTLBuffer; this is a platform contract, not a Vulkan portability guarantee.
The runtime retains execution dependencies and fences. Racing CPU/GPU accesses
are not granted new synchronization semantics.

Every supported Vk startup runs the production file-backed two-alias probe:
CPU writes through a distinct MAP_SHARED mapping, GPU copies from the import,
then GPU writes and CPU reads through that mapping after a fence. Failure is a
startup error. Successful startup discards the probe's temporary imports and
resets its phase counters so neither probe fences nor probe regions masquerade
as guest work/import use. Required validation also fails on any probe error; only a platform
without admitted import capability reports supported=false and skips. This catches
both coherence failures and driver/allocation failures instead of reporting a
passing unused import path. All other platforms retain the mirror implementation.

## Validation and measurement

CPU tests cover region lifetime, adjacent/overlapping physical regions, permission
holes, changed memory tables and non-importable backings. GPU tests exercise CPU
writes before consecutive submissions, GPU writes before label callbacks, delayed
publication, refused/faulting draws, exact render output, all admitted tiling
layouts and depth planes. The existing 56 public GPU tests and compute differential
tests remain gates. A single r8 script compares the same shared-file sequence
(submits 563/564) with imports disabled and enabled, after warmup, then takes one
GPU timestamp pass. It reports per-phase time, imported/fallback regions and
bytes, and remaining copies; live 24-draw fidelity is still unconfirmed.

This is the intended design, not a claim of measured improvement. Results and any
implementation limitations are recorded below after validation.

## Implemented admission and remaining copies

Imports use 256 MiB windows whose offsets and lengths meet the device's alignment,
with retained fd ownership and a separate aligned MAP_SHARED alias in Vulkan.
Positive and negative window results are cached for the Vulkan device lifetime;
transport reset destroys that device and its retained aliases. SET_MEM_TABLE
changes are compared by exact owning-fd identity and region metadata; an unchanged
process MAP table does not certify an old physical import current. This first
version conservatively retains replaced imports until device destruction.

R8 initially admitted direct shader pages only when the old 16 KiB frame
alignment was satisfied. R8d uses a 4 KiB internal translation granule, independent
of both the guest VM page size and the 16 KiB host-import allocation alignment. Partial-page byte coverage is unchanged. Adjacent
host-resolved fetch spans merge only if their device addresses are contiguous;
a mirror/import boundary cannot create a false contiguous binding. A backing's
complete shared-file table is a cache key, not address permission.

Colour and depth LOADs take GPU-private snapshots, shared by valid-prefix recovery.
The draw command buffer performs the existing byte-wise CPU-wins colour merge,
or the depth whole-plane store when changed, guarded by the GPU fault-status
predicate. Fault recovery publishes after validating the reconstructed prefix. Deferred depth stays on the GPU. This retains the original publication
boundaries, including attachment switches; it does not move stores earlier to
rely on a new interpretation of GCN early visibility. A GPU LOAD snapshot is taken
when the queued LOAD executes. CPU writes racing an unsynchronized draw cannot
be promised the former CPU-recording snapshot time; synchronized writes before
SUBMIT and at EOP callbacks are explicitly tested. The publication merge still
preserves different CPU bytes observed since that GPU snapshot.

Normalized and integer native images expand directly from imported RAM. Floating
formats retain the existing special-value/bounded-range CPU admission scan and
raw snapshot fallback; this limitation is counted by native checked bytes. No
claims about eliminating those reads are made. Private depth-only colour scratch
is cleared on the GPU and its unused result is not copied to the CPU. Mirror
metadata, launch parameters, expanded indices, fault statuses and non-importable
regions still use ordinary buffers. `target_written_bytes` counts CPU stores;
`direct_published_bytes` counts GPU publication extents (which can be unchanged).

The importer requires the platform contract above as well as HOST_VISIBLE |
HOST_COHERENT and external-buffer/host-pointer compatibility. The flags do not
cover original-pointer aliases under Vulkan's portable cache rules. No additional
flush/invalidate is needed under the admitted shared-MTLBuffer contract; explicit
barriers and completed fences remain mandatory. The required capability probe
exercises the production importer through a distinct CPU mmap alias in both directions.

Sources: [host-pointer ownership and host access](https://docs.vulkan.org/refpages/latest/refpages/source/VkImportMemoryHostPointerInfoEXT.html),
[host access and coherent memory](https://docs.vulkan.org/spec/latest/chapters/memory.html#memory-host),
[submission and host write ordering](https://docs.vulkan.org/spec/latest/chapters/synchronization.html#synchronization-submission-host-writes).

## Validation status

CPU gates and Metal benchmark results are recorded here after the frozen-source
r8 script finishes. The worker's sandbox currently cannot initialize Metal
(`create instance: ERROR_INCOMPATIBLE_DRIVER`); that is not a GPU test pass.

### R8 gate failure and R8b correction

The supervisor's r8 run passed the 378-surface compute differential, 144 exact
expansion profiles and production host-import alias probe on Apple M5 Pro
(coherent memory, alignment 16384). The renderer gate stopped at 51 passed / 5
failed. All five failures were the same cold-depth panic: the import-enabled
condition unwrapped an absent Vulkan device while setting up a mirror-backed
depth attachment, before the renderer's lazy device creation. They were not
failures of the imported-memory compute kernels. No r8 throughput measurements
or import-specific gate results were produced.

R8b selects the optional device by availability and configuration; cold fallback
LOADs no longer require an existing device. Its CPU regression reaches the actual
depth LOAD in eight colour/depth, CPU/GPU tiling and import-enabled/disabled
combinations. It confirms an 8192-byte depth LOAD, a later index-extent refusal,
preserved labels and no GPU commands. All release CPU checks pass: 58 runtime
library, 5 auxiliary runtime, 70 draw, 33 execution, 12 Vulkan and 30 transport
tests (208 total). `git diff --check` and shell syntax validation pass.

The fresh, prebuilt r8b script uses `/private/tmp/t5-perf-r8b-source`, runs the CPU
regression before the GPU gates, and refuses a stale source fingerprint. The
Metal rerun and throughput comparison were pending at that handoff; no GPU pass
or performance improvement was inferred from the CPU regression.


### R8b selection failure and R8c correction

The supervisor's r8b logs pass all 56 renderer gates and the compute gates. The
production host-import probe again reports supported=true, alignment=16384 and
coherent=true. Three of four imported-RAM gates fail because submits never select
imported memory; the direct DrawEngine gate passes. This distinguishes submit
plumbing from device support and fixture-window alignment.

The submit executor wraps the backing in CommandBacking to retain owned root-IB
snapshots. That wrapper forwarded ordinary backing methods but inherited the
empty defaults for shared_regions and shared_region. Consequently shader mirrors
saw no shared table, and attachments/textures saw no shared ranges. The standalone
probe and direct DrawEngine gate bypassed that wrapper. R8c forwards both read
capabilities, preserving the exact owning-fd identity and MAP-table authority.

Direct GPU stores cannot bypass the wrapper's patch_roots bookkeeping when they
overlap a future admitted root-IB snapshot. A separate shared_write_region
capability refuses those ranges with admitted_root_overlap; their publication
continues through the CPU write path that patches the snapshot. Already-consumed
roots and adjacent resource ranges remain eligible. A CPU regression exercises
the actual wrapper, including forwarding, overlap/adjacency and snapshot updates;
the GPU differential set now includes a render target aliasing a future root IB.

All import rejection paths report named request/byte counters, including missing
shared tables/ranges, fragmented physical ranges, region/window alignment,
shader frame alignment, floating texture validation, command-snapshot overlap and
driver allocation failures. A first-occurrence diagnostic prints each reason;
failed driver creation additionally prints its original error. Positive windows
print their extents and device-address alignment. Counters count attempted ranges
and may overlap or repeat; they are not unique physical byte totals. The sequence
log reports per-submit deltas for both rejection reasons and remaining copies.
Every measured import submit must select imported shader pages, attachment LOADs
and guest publication, so a probe-only success cannot masquerade as a successful
import benchmark.

R8c release CPU checks pass: 59 runtime library, 5 auxiliary runtime, 70 draw,
33 execution, 13 Vulkan and 30 transport tests (210 total). The new Vulkan CPU
test admits the fixtures' 16 KiB windows, including an 8 KiB D16 range inside an
aligned shared region, and names rejected edges and window crossings. These CPU
results do not validate GPU coherence or rendering. The fresh r8c script runs
compute/probe gates, the four import gates, all 56 renderer gates, the copy/import
sequence comparison and one import timestamp pass. The worker sandbox still
cannot initialize Metal; r8c GPU results and performance remain unmeasured.


### R8c sequence failure and R8d fragmented imports

The supervisor's r8c run passes compute, all four import gates and all 56 renderer
gates. Copy control means are 139.9 ms (563) and 489.5 ms (564), with zero CPU tiling.
The import run fails its required-use assertion, correctly rejecting a fallback
measurement. There are no failed driver-import windows. The measured 563 reports
25 physical_fragments rejections covering 172608768 requested bytes and 26
native_float_validation requests covering 870400 bytes. Warm 564 has 111 physical
fragment rejections covering 519070464 bytes. At each window's initial binding,
35576 shader_frame_alignment and 35659 shader_page_fragments rejections prevent
all shader import use. The 4.16 GB of retained imported windows and 390 MB selected
by admission probes are not evidence that draws used those addresses.

Metadata-only inspection of each of the three captured dumps finds 47546 MAPs:
47508 are exactly 4 KiB, all have virtual and physical bases aligned to 4 KiB, and
only 3002 have both bases aligned to 16 KiB. No capture or shader bytes are copied
into the repository. The small public fixtures' contiguous physical allocations
had hidden two separate constraints: attachment/texture admission required one
physically contiguous range; shader admission required one physical 16 KiB frame.

R8d retains the existing aligned file imports and introduces cached immutable
4 KiB translation views over their checked MAP fragments. A view uploads an
initial byte offset and one 64-bit physical address per subpage, never guest
payload. Contiguous ranges within one imported window keep the direct path.
Views can span several MAPs, backing owners and 256 MiB import windows. Subpage
physical discontinuities that cannot represent a word safely retain a named
fallback; physically self-aliasing publication ranges use ordered CPU stores to
avoid racing compute invocations. Command-snapshot overlap still uses its CPU
publication guard. Every fragment is checked through MAP/backing authority.

Attachment LOADs gather from imported fragments into the GPU-private baseline
already required for valid-prefix replay. Copy regions are grouped by source
buffer. Detiling reads that baseline; prefix recovery never re-reads newer guest
RAM. Native texture expansion reads through the view directly. After fault
validation, publication resolves each destination word through the view while
retaining the colour byte merge and depth unchanged-plane policy. Rendering
still never writes imported target bytes before an existing publication point.

The graphics shader ABI now translates 4 KiB frames, with exact byte coverage and
unchanged fault/feedback checks. Its L2 is 128 KiB of frame entries plus 128 KiB of
coverage pointers; the root's safe speculative-lookup allocation grows to 256 KiB.
Guest VM page sizes, the generic recompiler's default 16 KiB walk, and the 16 KiB
fault/launch tail are unchanged. Feedback retains its independent 16 KiB granule.
Host-resolved spans merge only across physically contiguous addresses. Timestamp
measurements must check the cost of the additional shader walks on fragmented
vertex buffers; CPU validation alone cannot establish a performance improvement.

A fifth import gate covers eleven fragmented fixture shapes, comparing all guest
bytes and label observations against copy controls. These include a 1920x1088
colour/D16 target, multiple import windows/files, depth handoff/cropping, partial
feedback aliases, vertices on separate physical pages, and independent software
sampler checks for exact 8/16-bit filtering. It also exercises the self-alias
publication fallback. The fault-prefix gate now uses fragmented backing and
checks both no early target stores and recovery from the original LOAD baseline.
CPU tests check transformed fixture bytes/permissions/aliases, emitted 4 KiB walk
results and safe lookup addresses, and view translation against a byte-address
oracle. New view/table counters accompany the named fallback counters. Every
measured sequence submit now requires texture use in addition to imported shaders,
attachments and publication.

The r8d script freezes fresh source, runs CPU shape/walk regressions, compute and
five import gates, all 56 renderer gates, copy/import throughput and one import
GPU-timestamp pass. GPU results remain pending on Metal. The worker's broad
recompiler test invocation reached non-ignored GPU tests and failed to initialize
the sandbox's Vulkan driver; its explicit CPU library/page-walk suite passes.

R8d CPU validation: 168 runtime tests, 14 Vulkan tests, 30 transport tests and
10 recompiler library/page-walk tests pass (222 total). Authored compute shaders
compile and pass spirv-val; shell syntax and git diff --check pass. No r8d Metal
rendering, coherence or speed result is inferred from these CPU checks.


### R8d renderer upload-budget failure and R8e sparse initialization

The supervisor's r8d Metal run passes compute and all five import gates, including
large fragmented colour/depth, exact samplers and fault-prefix recovery. Renderer
results are 55/56. The remaining gate fails at the unchanged mirror upload bound,
not at a pixel, refusal, fault-register or EOP assertion: mirror_uploaded_bytes is
606208 against the existing strict limit of 400000. The fixture uses PageImages,
which offers no shared-file capability, so its path does not exercise imported
attachment gather/scatter. No r8d throughput benchmark ran.

The root cause is full staging of the enlarged sparse 4 KiB translation metadata.
The mirror now occupies 589824 bytes for this small layout; the initial upload
plus another 16384-byte tail reset already exceeds the old bound. There is no
evidence in this failure that unchanged MAP payload was uploaded in full twice.
The renderer test and its numeric limit are unchanged in R8e.

R8e partitions dirty mirror spans into zero and nonzero chunks. It records GPU
buffer fills for zero runs in the same draw command buffer and stages only the
remaining chunks. Every byte of new or stale memory is still initialized: zero
bytes are filled, never assumed already zero. Immediate draws retain ordinary
synchronous writes. No new publication or fence boundary is introduced.

Fills participate in the existing written-range accounting, original-input
snapshots, valid-prefix replay, discarded-tail invalidation and heap retirement.
The same transfer barriers protect both copies and fills. Separate queued mirror
clear and executed GPU heap clear counters prevent the saved staging traffic from
being hidden; execution counts include prefix replays, while queued counters can
include later-cancelled commands. The sequence report prints both beside actual
staged and uploaded bytes.

A CPU regression initializes poisoned simulated device memory using the authored
fixture and the production range planner. Its initial mirror stages 36864 bytes
and clears 552960 bytes; an unchanged second draw stages zero mirror bytes and
clears its 16384-byte tail. It compares every resulting byte, then checks MAP
revocation and relocation. A separate batch byte oracle mixes fills and uploads,
checks each prefix recovery, and reconciles cancelled writes using the actual
invalidation ranges. These are CPU results, not a claim of Metal execution.

The fresh r8e script runs these CPU regressions, then the exact previously failing
renderer gate before the other GPU gates. It keeps the full compute/import and
56-renderer gates, copy/import sequence comparison and single timestamp pass.
No r8e Metal or performance result is available in the worker sandbox.

R8e validation (2026-10-28): 169 runtime, 15 Vulkan, 30 transport and 10
recompiler library/page-walk CPU tests pass (224 total). Shell syntax and
`git diff --check` pass. The complete renderer test file is byte-identical to the
r8d frozen source; no assertion or threshold was relaxed.


### R8e remap upload-ratio failure and R8f audit

The supervisor's r8e Metal run passes the resident 400000-byte gate but stops at
the strict three-draw remap upload ratio (55/56). The complete gate inventory,
per-gate fill invariants, CPU audit, red/green combined reproduction and correction
are recorded in [the heap fill gate audit](t5-heap-fill-gate-audit.md).

Sparse first uploads exposed the old page-sized MAP-rebuild update granularity:
CPU reproduction stages 12288 + 8192 + 8192 bytes, exceeding twice the initial
upload. Word-granular differences in the trusted prefix reduce this to
12288 + 4 + 36 with 64-bit pointers. Former launch storage remains fully rewritten,
even if canonical bytes are zero. Renderer assertions remain strict; the failed
ratio message now reports counters. R8f audits 16 related public GPU gates before
the compute/import and full renderer suites, then runs the unchanged sequence
comparison and single timestamp pass. No Metal improvement is claimed before the
supervisor's rerun.


## Pre-merge corrections, 2026-10-28

Fragmented translation tables have a hard bound of 1024 views and 16 MiB of
logical table bytes per device between retirements (allocation count is bounded
independently of driver memory-requirement padding). Budget or table allocation
failure returns a named mirror fallback, never a draw fault. If pressure occurs
after an imported LOAD, publication reads back both the exact private LOAD baseline
and private output and uses the existing CPU colour merge/depth store semantics.
It does not take a newer guest snapshot as the baseline.

At a completed submit boundary with at least 128 views, the runtime first proves
there are no pending draws, resident targets or held depth, discards cached imported
texture descriptors, and retires the tables and read-view keys. Vulkan checks for
an empty command queue and releases the completed recovery owners. Every submission
is synchronous; uncertain fence completion fail-stops before this point. Epochs
reject stale handles even if Vulkan reuses a table address. Physical imported
windows remain device-lifetime allocations, as before. A long submit that reaches
the hard bound uses mirrors until retirement; capacity failure is not negatively
cached. Counters expose active views/bytes and total retired views.

Host shader, user-pointer and index reads now consult held depth as well as dirty
resident colour. The new refusal regression executes depth-only A, read-only B
that selects handoff then refuses its index extent, and indexed C over bytes
modified by A. It checks C's actual host index snapshot against published depth
and compares deferred execution with eager publication, including memory, errors
and completion events. A CPU regression covers the held-only dependency state.

The benchmark's pipeline_hits counts graphics reuse; compute_pipeline_hits counts
vertex pre-pass reuse. pipelines_created still includes both, so a measured submit
must compile neither. See [the pre-pass and merging note](t5-vertex-prepass-render-pass.md)
for the mechanisms, exactness limits and Metal commands.

Local validation: vkEnumerateInstanceLayerProperties returned VK_SUCCESS with zero
layers; VK_LAYER_KHRONOS_validation is not installed. Vulkan instance creation in
the worker sandbox fails with ERROR_INCOMPATIBLE_DRIVER because Metal is unavailable.
CPU passes do not establish GPU validity, coherence or performance. The production
importer must be rerun with validation layers on the supervisor's GPU host when
that layer is available.

Final local CPU validation after all review corrections: 452 passed, zero failed
(181 runtime, 21 Vulkan, 30 vhost, 10 recompiler library/page-walk, 23 tiling,
71 PM4, 46 drawstate, 11 surface and 59 GCN). Release/offline suites were used;
GPU tests stayed ignored. Both modified Rust crates pass rustfmt checks,
`tiling.spv` and `publish.spv` pass spirv-val for Vulkan 1.1, gate command blocks
pass bash syntax, and git diff --check passes. The Metal inventory contains
59 public renderer gates, five import differentials and four Vulkan gates.
No Metal execution or performance result is inferred. Beads status/notes could
not be updated because the sandbox denies the shared Dolt LOCK file; op-xe1.17
has not been closed, and no commit or push was made.
