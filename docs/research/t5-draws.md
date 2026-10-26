# T5 draws — op-xe1.6

2026-10-26, branch `t5/draws`, base `ad73453`. Owner decision: graphics now.
Chapter 09 was read in full; architecture and ADR files are not changed.
No new unemups4 implementation is copied or linked. Existing reviewed
PM4, drawstate, surface, tiling, GCN and SPIR-V crates supply the boundaries.
All private captures and frames remain outside the repository.

## Supervisor GPU validation — 2026-10-26

**MEASURED (supervisor run, real macOS session, reported 2026-10-26):**
`direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop` **PASS**
on Metal/MoltenVK, and
`private_compositor_shaders_validate_and_unknown_cp_state_is_refused`
**PASS** using the private dependency capture. These measurements validate
the first slice's synthetic draw/writeback-before-label path and the old
missing-state refusal. They supersede the original worker's lack of an
accessible GPU; they are not worker reruns or a captured clear execution.
The supervisor committed that slice as `16fea9b` on `t5/draws`.
Historical worker results below retain their original measurement boundary.

## Phase 1: captured submissions, before execution changes

**MEASURED:** r98-nodraw `gpu-captures.json` has 4,096 IB records, all
context 2 / PID 1403 (GnmCompositor). The bounded capture has files for
836 IBs; later records lack bytes after the 512-KiB observation budget.
It is a startup sample, not an exhaustive steady-state or ShellUI capture.
The recovered streams contain 225 `DRAW_INDEX_AUTO` packets (count 3,
initiator 2), primitive type 4 (triangle list). There are two otherwise
identical states, alternating colour target bases (113 and 112 draws).
There are no captured indexed/indirect draws, dispatches, DMA packets or
ShellUI draw streams. ShellUI content cannot be classified from absent IBs.

| Item | Observed state / boundary |
| --- | --- |
| Stages | VS and PS; one program pair, VS RSRC1 `0x032c0001`, RSRC2 0; PS RSRC1 `0x002c0000`, RSRC2 8 |
| Shader feature classification | r98 captures IBs, not shader memory. Image T#/S#, LDS, buffer loads, calls and instruction support remain **unknown** until a dependency capture. Never infer executable status from a program address or packet type. |
| Exports | POS format 4; COL format 4 (FP16 ABGR), Z format 0; PerspCenter allocated/enabled, NUM_INTERP 0 (the clear PS does not read barycentrics) |
| Colour target | FORMAT 10 (8_8_8_8), NUMBER_TYPE 0 (UNORM), COMP_SWAP 1 (ALT/BGRA), slot 10 display tiling, pitch 1920, padded height 1088, single slice/sample |
| Blend | disabled (CB_BLEND0_CONTROL 0), target/shader masks 0xf; CB normal, ROP3 copy |
| Depth/stencil | DB_DEPTH_CONTROL 0: no depth/stencil tests or writes |
| Viewport/scissor | 1920x1080 visible region, negative Y viewport scale |
| Clears | No CB fast-clear metadata, DMA or compute clear is observed. A fullscreen draw is a candidate clear, not proof of constant shader output. Uniform CPU memory/scanout is not proof that a clear executed. |
| Synchronization | 1,457 EOP packets, 504 ACQUIRE_MEM; no change to ordered label publication is authorized |

**READ:** ports 8a–8d support SALU, VALU, control flow, SMRD and
MUBUF/MTBUF address-based buffer access. MIMG requires 8e; DS/LDS requires
8f. Other named compiler refusals (whole-wave operations, unproven
uniformity, unsupported MODE, memory rules) remain refusals as well.
The production graphics HostAbi and Vulkan draw backend do not yet exist
at the base revision; the Vulkan differential runner is compute-only.

A fresh dependency capture is necessary to complete the shader inventory
and to replay a frame. The old IB-only sample cannot meet a pixels regression
requirement by itself. The first coherent execution slice will be selected
from measured shader features, with no shader replacement or fixed-function
vertex-fetch approximation.

## Fresh dependency capture and the actual later UI draws

**MEASURED:** `/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/`
contains `draw-frame.opgpdump`: 513 private 16-KiB page images (about
8.1 MiB), protocol MAPs, and the first direct-draw submit's original IBs.
It includes the initial shader code, embedded vertices, colour constants,
render target and label pages. It is a startup **submit**, flip_token 0;
no atomic displayed-frame association is claimed. The existing r98 IB-only
capture could not provide these dependencies. No private bytes are in git.
The capture adapter preserves original MAP permissions. Its conservative
candidate-page collection covers this direct startup case, not arbitrary
T#/S#, fetch-shader chains or future frame captures.

The initial VS is 19 dwords / 13 instructions. It constructs a V# from
`s_getpc_b64`, reads three float4 vertices through
`tbuffer_load_format_xyzw`, exports POS0 and a zero PARAM0. The three
positions are (-1,-1,0,1), (3,-1,0,1), (-1,3,0,1): a fullscreen triangle.
The PS is 11 dwords / 9 instructions: a user V#,
`s_buffer_load_dwordx4`, two packed f32-to-f16 conversions, compressed
MRT0 export. Its captured colour is (0,0,0,0). These are buffer reads,
not image accesses, and neither stage uses LDS. Both programs compile with
ports 8a–8d and the new ABI, with native and spill SPIR-V passing
`spirv-val --target-env vulkan1.1`. Executing this shader pair faithfully
would clear to transparent black; it cannot invent nonuniform UI content.

SHA-256 of reachable startup shader extents (fingerprints only):

| Stage | Bytes | SHA-256 |
| --- | --- | --- |
| VS | 76 | `73165d18ad86affd4ba6fd8b055ba637f62eac73a89871d416d9473f93cf08b7` |
| PS | 44 | `0c55ba835c9536216ac00c4ee236d123299d7f1bf303ec4dffac33b4d29da7ea` |

**MEASURED:** longer S24 observations reach later geometry that r98's byte
budget misses. A bounded, 64-entry live catalogue reads each newly seen
stage and its user-pointer fetch subroutines through MAPs, recording
instruction names/counts, launch, exports and draw state. It stores no
shader bytes. Addresses are diagnostic catalogue keys only; execution
always re-reads code and never uses address-keyed compilation results.
The observed classes are all on the compositor's context 2, not a direct
ShellUI context. This does not establish that ShellUI submits no work;
it establishes which context was actually observed composing the output.

| Class / observed program extents | Packet / topology | Shader features | Classification |
| --- | --- | --- | --- |
| Initial 19-dword VS + 11-dword PS | AUTO, 3, triangle list (4) | Code-relative MTBUF vertices, scalar V# colour, POS/PARAM + compressed FP16 MRT0; no images/LDS | Shaders executable with 8a–8d; draw blocked by unknown CP clear-state raster inputs |
| Later clear, 16-dword VS + 14-dword PS | AUTO, 3, triangle list | Vertex-ID arithmetic, scalar V# colour, trace marker, FP16 MRT0; no images/LDS | 8a–8d features; clear-state blocker; one version uses DX clip-space control |
| Later constant clear, 16-dword VS + 9-dword PS | AUTO, 3, triangle list | Vertex-ID arithmetic, constant packed colour; no images/LDS | 8a–8d features; clear-state blocker |
| Vertex-colour rectangle: 37-dword VS + 12-dword fetch + 57-dword PS | AUTO, 4, triangle strip (6) | VS buffer fetch, transform ALU, POS0/PARAM0/PARAM1; PS scalar buffers, VINTRP, colour ALU, FP16 MRT0 | No 8e/8f requirement; needs executor fetch-call, interpolation, strip and blend support beyond this first slice |
| Textured rectangles: same VS/fetch pattern + 67-dword PS | AUTO, 4, or OFFSET_2, 30; triangle strip | PS `image_sample`, T#/S#, `s_wqm_b64`, interpolation, scalar buffers and FP16 MRT0 | **Blocked by 8e images**; not approximated |
| Filtered rectangle: same VS/fetch pattern + 341-dword PS | AUTO, 4, triangle strip | 21 `image_sample`, one `image_get_lod`, T#/S#, WQM, interpolation, EXEC narrowing and ALU | **Blocked by 8e images**; additional control-flow proof needed after 8e |
| Procedural rectangle: same VS/fetch pattern + 160-dword PS | OFFSET_2, 30, triangle strip | Scalar buffers, interpolation, arithmetic/sqrt, VCC branch; no image or DS instruction | No 8e/8f requirement; executor interpolation/indexing/blend and compiler VCC-uniformity acceptance must be established, not presumed |

There are eight state/program catalogue entries because the sampled-texture
pair occurs in both AUTO and OFFSET_2 classes. No observed main or fetch
program uses DS/LDS (8f). This is a measured corpus boundary, not a claim
about all firmware shaders. Shader byte offsets/addresses are retained only
in private logs; lengths/features above are derived facts.

**MEASURED:** later targets retain BGRA8 UNORM, slot 10 display tiling,
1920 pitch / 1088 padded rows, one slice/sample, and FP16 ABGR colour
export. The later pipeline uses CB_BLEND0_CONTROL `0x65010504` (RGB SRC_ALPHA / ONE_MINUS_SRC_ALPHA, alpha ONE / ONE_MINUS_SRC_ALPHA, additive with separate alpha), two
interpolated parameters (one for the first rectangle variant), and
DB_DEPTH_CONTROL `0x700794`: Z_ENABLE=0, Z_WRITE_ENABLE=1,
STENCIL_ENABLE=0, no bound DB target. DB_RENDER_CONTROL is unwritten and
remains a clear-state gap. It is not evidence of a depth clear. The
stencil-ref words being set do not mean stencil testing is enabled.
No shader has MRTZ export. T#/S# sampling and framebuffer blending are
separate requirements; neither can be replaced by drawing a solid quad.

## First execution slice and its explicit admission boundary

**READ:** `--draws` (offline replay or live vhost) enables the new
`DrawEngine`; `--no-draw` and `Runtime::default()` retain synchronization-only
execution. Transport reset preserves this selected mode. No kernel PM4
interpreter, per-process policy, shader substitution, or unemups4 checkout
dependency was added. This is authored OpenProspero code reusing reviewed
crates. `graphics/vulkan` reuses the repository's BSD port-8d device/loader
setup and adds an isolated unsafe Vulkan leaf; it needs independent review
before merge, especially because GPU execution is unvalidated here.

The admitted slice is one-instance direct triangle lists, straight-line
lane-invariant shaders, runtime buffer reads by VA, one BGRA8 UNORM target,
no interpolated PS parameters, no depth/stencil, disabled blend, copy ROP,
explicit raster/scissor state. Other states receive named counted refusals.
Images and LDS have their own reasons (`skipped_images_8e`,
`skipped_lds_8f`). Calls, strips, indices, interpolation, enabled blend,
other formats, shader writes and loops are not silently mapped to this
slice. General pipeline/module caching and timeout support for shader
loops are deferred; there is no interpreter execution fallback.

**READ, chosen memory/rendering model:** each draw mirrors the complete
readable per-context MAP set into an executor-owned, 16-KiB-aligned Vulkan
buffer (128-MiB total mirror budget). An L1/L2 table implements port 8d's
40-bit VA contract. Guest addresses are never host pointers. No V# origin
tracking or fixed-function vertex bindings exist: translated SMRD/MUBUF/
MTBUF instructions decode V# fields and calculate addresses in the shader.
Read-only shader resources make duplicated read aliases coherent for this
slice. Partial 16-KiB shader mappings are a named refusal, not widened
permissions. MAPs stay borrowed until synchronous completion, preventing
revocation during device use.

The resolved CB surface is read through MAPs and detiled using the existing
AddrLib-verified layout. Vulkan renders with LOAD/STORE into an optimal
image, then completes a fence, copies pixels back, retile-preserves padding,
and writes through the original writable MAPs. Destination permissions and
backing extents are checked before GPU submission. Shader faults withhold
image publication and fault the submit. Existing EOP/label handling runs
only after this synchronous draw returns; it was not replaced or suppressed.
The model copies data, rather than importing guest RAM, and does not promise
performance or atomic snapshots against concurrent unsynchronized CPU writes.

The ABI has a 96-byte push block: u64 page root at 0, fault address at 8,
VS/PS user-SGPR arrays at 16/24, runtime-zero u32 at 32, reserved zeros
through 95. User SGPR contents live in the owned device heap. POS0 maps to
Vulkan Position with homogeneous -w..w to 0..w Z remapping; compressed
FP16 MRT0 is unpacked to the colour output. No 64-lane subgroup is requested.
Virtual lane 0 is used only after refusing explicit EXEC reads/writes,
comparisons, lane operations and nonstraight control: the accepted programs
cannot observe its choice. All emitted invocations start active.

One narrow recompiler addition supplies that explicit entry-active fact,
default false for every existing ABI. It removes dead old-VGPR reads from
full-EXEC VALU/buffer writes until the first EXEC write, without supplying
values for undefined sources. Without this, valid vertex fetches were
refused for the inactive-lane preservation value of an uninitialized VGPR.
Regressions check undefined sources and invalidation after an EXEC write.

**READ, compilation ladder:** native pipeline first; on
`graphics pipeline: ERROR_INITIALIZATION_FAILED`, retry once with register
storage rewritten to a dynamically indexed Private array (index XOR the
ABI's runtime-zero push word); then a named spill failure. Private storage
keeps the recompiler's separate program function ABI. This is not a claim
that the S21 Function-array rescue measurement transfers to this variant:
GPU rescue/performance validation remains outstanding. Both rungs preserve
the default GCN NaN policy. No host-NaN deviation or f64/subgroup workaround
is enabled.

## Clear-state and validation blockers

**READ:** `ShadowRegs::clear_state()` deliberately leaves unwritten context
registers unknown until a caller installs a real CP image. The startup
capture lacks DB_RENDER_CONTROL, PA_SU_SC_MODE_CNTL, VGT_SHADER_STAGES_EN,
CB_BLEND0_CONTROL and the window/generic scissor state. Later draws still
lack the scissor state and DB_RENDER_CONTROL. Zero or a full-screen
scissor is not established by this evidence. The executor reports
`skipped_clear_state_raster`; `install_clear_state` accepts an explicit
caller-supplied image but there is no manufactured production default.
This pre-existing dependency prevents even the buffer-only captured clear
from being admitted faithfully.

**MEASURED:** the synthetic end-to-end Vulkan pixel test was attempted
and failed at `vkCreateInstance` with `ERROR_INCOMPATIBLE_DRIVER`.
`vulkaninfo --summary` independently reports: Metal is unavailable on this
device, so MoltenVK cannot provide Vulkan. This sandbox permits no
unsandboxed escalation. It is **not** a successful pixel, blend, fence or
retile validation on a GPU. The test remains explicitly ignored by default
and fails when requested without a functioning device.

**MEASURED:** standard runtime tests pass (21 library, 4 display,
22 execution, 4 new non-GPU draw tests; 3 external/GPU tests ignored).
The explicit private-capture test passes: both shader rungs validate and
the unmodified startup submit is refused for missing CP state. Seven
existing compiler refusal tests pass. Runtime/all-target and Vulkan
clippy with `-D warnings`, and six S24 harness tests pass.
The synthetic vertex descriptor/positions are independently checked with
the interpreter; the Vulkan test additionally checks pixels inside the
EOP callback to catch premature labels when run on a device.

**Not achieved:** a captured nonuniform frame regression, a successful
GPU draw-to-guest-pixels measurement, or visible ShellUI geometry. The
startup dependency capture is a uniform clear submission, and the later
textured UI is blocked by 8e. Neither is replaced with authored UI pixels.
This bead is not complete. The first renderer slice is reviewable code,
not an end-to-end completion claim.

## Reproduction

All paths below are private artifacts; the firmware base image and modules
are reused from the existing scanout experiment. No full kernel rebuild
or console experiment is claimed.

```sh
RUSTC_WRAPPER= cargo build --offline --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-draws-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-draws-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail --label final --wait 100 \
  --module /private/tmp/t5-scanout-modules/orbis/orbis.ko --opgpu-draws \
  --opgpu-module /private/tmp/t5-scanout-modules/opgpu/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/debug/opgpu" \
  --opgpu-frames /private/tmp/t5-draws-s24/final-frames

OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump \
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_compositor_shaders_validate_and_unknown_cp_state_is_refused -- --ignored

# Needs a working Vulkan device; failure is not converted into a skip/pass.
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml \
  --test draws direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop -- --ignored
```

## Final S24 result and count boundary

**MEASURED:** the final run in `/private/tmp/t5-draws-s24/runs/final`
reports status `ok`. It uses the final draw-admission and per-opcode
instrumentation, including shader re-reading before refusal, not the older
address-keyed diagnostic shortcut. Queue reset retains mode=draws.
Its stopped summary has 2,746 submits, 728,851 packets, zero protocol
errors, and **zero executed draws**. Refusals are 1,985 missing clear-state
raster inputs, 3,061 unsupported draw classes, and 9,134 images/8e.
No class overflows the 64-entry diagnostic catalogue.

| Observed draw signature | Count |
| --- | ---: |
| AUTO, triangle list, 3 vertices, 1 instance | 1,985 |
| AUTO, triangle strip, 4 vertices, 1 instance | 8,132 |
| OFFSET_2, triangle strip, 30 indices, 1 instance | 4,063 |

The eight catalogue counts are: initial clear 953; later scalar-colour
clear 2; constant clear 1,030; vertex-colour rectangle 2,046; sampled
AUTO rectangle 5,070; filtered AUTO rectangle 1,016; sampled OFFSET_2
rectangle 3,048; procedural OFFSET_2 rectangle 1,015. The later counts
are consistent with recurring UI batches containing one constant clear,
two vertex-colour rectangles, five sampled strips, one filtered strip,
three sampled indexed strips and one procedural indexed strip. That batch
interpretation is an **inference from counts**, not a complete ordered
frame replay or proof that each submit equals one displayed frame.
Capturing the exact flip boundary remains a proposed task below.

**MEASURED:** the runtime sees 19,609 EVENT_WRITE_EOP, 10,913 ACQUIRE_MEM,
1,031 WRITE_DATA, 10,117 DRAW_INDEX_AUTO and 4,063 DRAW_INDEX_OFFSET_2
packets. It sees no DRAW_INDEX_2, indirect draw, dispatch, DMA or
RELEASE_MEM packet in this run. This establishes the submitted runtime
corpus, not activity on compute queues that have no implemented transport.
Clears in this corpus use graphics draws; no CB metadata fast clear is
observed. Sampling shaders use T# starting at s0 and S# at s8 after scalar
resource loads. No image descriptor is replaced by an inline V#.

**MEASURED:** all 87 saved 1920x1080 P6 scanouts are context 2 / output 1.
Every RGB byte is 17: uniform dark gray `#111111`, no geometry or UI.
Each file has SHA-256
`1b23d84ab72efac872609d9e94ea199edffda7b35b4d04a5281f8ea7ea1ccbc4`.
The manifest also has eight registrations and 41 presenter errors for
context 1 / output 0 (unmapped SysAvControl scanout memory). These are
presenter observations; they do not become submit errors or fabricate
pixels. All images, IBs, shader dependencies and raw logs remain under
`/private/tmp`, outside git.

The earlier `inventory` baseline saved 100 identical gray files. The
intermediate `draw-admission` run lost the selected mode on the transport's
initial reset and is not evidence of draw admission; that defect was fixed
and regression tested. `draw-inventory-final` then observed later UI
shaders and counted 23,894 8e refusals; its diagnostics cached feature
flags by address. The final run above removes that shortcut from admission
and supplies complete per-opcode/count evidence. No earlier run is treated
as a successful rendering result.

## Proposed beads, not created (owner instructed no bd)

| Proposed task | Concrete completion boundary |
| --- | --- |
| Obtain/validate the 11.00 CP clear-state image | Known raster, scissors, blend and DB state installed without guessed values; unmodified clear submit admitted |
| Validate the first Vulkan draw slice on an accessible GPU | Synthetic coloured triangle changes guest pixels before EOP; captured clear replay hash/statistics; validate retile, error and spill paths, then independent unsafe-leaf review |
| Execute buffer-only compositor rectangles | Fetch calls through MAPs, strips/indexed draws, exact parameter interpolation and blend `0x65010504`; validate the 57-dword PS and investigate the procedural PS VCC branch |
| Complete port 8e and bind compositor textures | MIMG sampling/get_lod plus real T#/S# origin, detiling, sampler and image-format handling; never substitute solid colour |
| Capture a complete nonuniform compositor frame | Ordered IBs plus every referenced page/state through a known flip boundary; private fixture with only expected hashes/statistics in git; replay headless and verify nonuniform pixels |
| Improve transfer/caching after correctness | Content-and-launch-keyed shader/pipeline cache, coherent page mirrors/imports; explicit loop dispatch limits before admitting loops |

8f is not a prerequisite established by this measured corpus. File it when
DS/LDS evidence requires it, rather than assuming every graphics shader
needs both unfinished ports.

## Proposed chapter 09 amendment (not applied)

> Draw execution is admitted only with known effective draw state and
> supported translated shader features. The runtime retains an explicit
> no-draw mode; unsupported draws have named counted refusals, including
> images (port 8e), LDS (port 8f) and missing CP clear-state inputs. The
> initial graphics backend renders into an optimal Vulkan image and writes
> the retiled result through MAPs before EOP labels. A device-accessible
> headless pixel replay and the production spill rung must be validated
> before this path counts toward T5. A uniform startup clear is not evidence
> of UI composition.

## Original op-xe1.6 handoff and git boundary (historical)

Work is left uncommitted. The requested `git add -- <explicit changed paths>`
failed before staging with:

```text
fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-draws/index.lock': Operation not permitted
```

No commit or push was attempted after that failure. Suggested branch commit
message when the repository metadata is writable:
`Add first Vulkan draw slice and document remaining T5 blockers`.
No bd command was run. Architecture/ADRs, tools/pins, tools/build/patches
and freebsd-src were not changed. The final post-review runtime suite and
clippy pass; the explicitly requested GPU test still fails at device creation.

## op-bmr.13: production CI CLEAR_STATE image — 2026-10-26

**READ (amdgpu) / ASSUMED (PS4), owner decision 2026-10-26:** production
contexts now install the Linux GFX7 CI context image. This is a real CP
image from amdgpu, not a measurement of the image loaded by PS4 firmware.
Console verification remains the separately owned bead. No architecture
or ADR amendment is applied here.

Source: Linux master commit `6b4b543fa18757297ac756a6fe6e64f506b7844a`,
`drivers/gpu/drm/amd/amdgpu/clearstate_ci.h`, supplied read-only at
`/private/tmp/amdgpu-clearstate/clearstate_ci.h`. Its verified SHA-256 is
`d7ee36f51e4d5679565b22d60af6a8fc745a225dbbd609ae6a3efc9466b9efbf`.
`graphics/pm4/src/clear_state_ci.rs` contains only the seven context data
extents, with AMD's complete 2013 MIT notice and provenance. The pm4 crate's
license expression records BSD-2-Clause AND MIT. The BSD generator
`graphics/pm4/gen/import_ci_clear_state.py` checks the pinned source hash;
neither builds nor execution need the source checkout. Reproduce with:

```sh
python3 graphics/pm4/gen/import_ci_clear_state.py /private/tmp/amdgpu-clearstate/clearstate_ci.h
cargo fmt --manifest-path graphics/pm4/Cargo.toml
```

The C extent starts are absolute **DWORD register indices**, not byte
addresses: `0xa000` maps to `ShadowRegs` context offset zero. Subtract
`0xa000` once; do not divide by four or add a second register-window base.
The import contains exactly 885 words:

| Absolute DWORD range (inclusive) | ShadowRegs offset | Words |
| --- | --- | ---: |
| A000–A0D3 | 000 | 212 |
| A0D6–A1E7 | 0D6 | 274 |
| A1F5–A1FA | 1F5 | 6 |
| A200–A29C | 200 | 157 |
| A2A0–A2A1 | 2A0 | 2 |
| A2A3 | 2A3 | 1 |
| A2A5–A38D | 2A5 | 233 |

Uncovered offsets are `0d4–0d5`, `1e8–1f4`, `1fb–1ff`, `29d–29f`,
`2a2`, `2a4`, and `38e–1fff`. Named omissions in the register catalogue
include PA_SC_RASTER_CONFIG / _1 (A0D4/A0D5), CS_COPY_STATE /
GFX_COPY_STATE (A1F3/A1F4), VGT_DRAW_INITIATOR / VGT_IMMED_DATA /
VGT_EVENT_ADDRESS_REG (A1FC–A1FE), VGT_DMA_SIZE / VGT_DMA_MAX_SIZE /
VGT_DMA_INDEX_TYPE (A29D–A29F), VGT_DMA_NUM_INSTANCES (A2A2), and
VGT_EVENT_INITIATOR (A2A4). They remain unknown after CLEAR_STATE, even
if an earlier packet wrote them. Explicit zero `HOLE` words *inside*
transmitted extents are imported: they are distinct from these gaps.
The existing Liverpool tiling model does not consume PA_SC_RASTER_CONFIG;
its absence is not filled or used as evidence of chip configuration.
Missing inputs consumed by draw admission still cause named, counted
refusals; the first eight missing-state diagnostics now list register names.

`ShadowRegs::with_ci_clear_state()` installs the image without applying it.
`Runtime::create` uses it; a real CLEAR_STATE packet resets only the context
window and restores exactly these words. SH/config/uconfig remain intact.
Standalone `ShadowRegs::new()` retains its explicit unknown-image contract;
`set_clear_state` remains a complete replacement. Capture diagnostics now
start from execution's pre-submit shadow and installed image. No-draw mode,
the MAP translation path, shader ladder, writeback and fence ordering are
unchanged.

The CI value PA_SU_SC_MODE_CNTL=4 selects FACE with neither cull bit set.
The fixed-function gate now accepts that selector; the Vulkan backend
already transmits it as clockwise winding. Other unsupported raster bits
remain refused. This admits the captured startup AUTO triangle without
inventing a zero reset image or changing shader vertex fetch semantics.

**MEASURED (worker, CPU):** the private startup submit derives with no
missing or unknown draw-state fields and passes the fixed-function gate.
Both captured shaders still validate in native and register-array spill
forms. Replacing the installed image with an empty image still refuses the
draw as `skipped_clear_state_raster`. These are admission and compilation
measurements, not pixel execution.

The PM4 tests pin every imported `(offset,value)` pair using an independently
computed FNV-1a-64 checksum `49e9185cc3bec18d`, test extent boundaries and
explicit holes, repeated restoration, replacement, unknown gaps and
non-context preservation. The runtime test checks context isolation and
application only on CLEAR_STATE. PM4/runtime default suites and clippy
(`--all-targets -- -D warnings`) pass, as do the two private CPU tests:
`private_compositor_ci_state_is_complete_and_admitted` and
`private_compositor_shaders_validate_and_unknown_cp_state_is_refused`.
The latter now explicitly removes the production image to preserve its
negative contract.

The new ignored GPU test `private_compositor_clear_executes_with_ci_state`
replays the original private submit through production state, requires one
executed draw, no skips/errors and six labels, checks every visible RGBA
byte is zero, requires the captured #111111 backing to change, and checks
padding below row 1080 is preserved. It stores no private bytes or images
in git. This is a uniform transparent-black clear test; nonuniform UI
requires the separate rectangle/texture work.

### Worker S24 observation and real macOS rerun

**MEASURED:** `/opt/homebrew/bin/vulkaninfo --summary` reports "Metal is
not available on this device" and `ERROR_INCOMPATIBLE_DRIVER` in this
sandbox. The worker therefore did not rerun ignored GPU tests. The
supervisor's earlier GPU passes above remain valid at their stated boundary.

The worker built the current backend and ran S24 with a 180-second
observation window, the existing S24 image/retail directory, and the prior
scanout module binaries (no kernel rebuild):

```sh
MAKEOBJDIRPREFIX=/private/tmp/t5-clear-state-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-clear-state-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label ci-clear --wait 180 \
  --module /private/tmp/t5-scanout-modules/orbis/orbis.ko \
  --opgpu-draws --opgpu-module /private/tmp/t5-scanout-modules/opgpu/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/debug/opgpu" \
  --opgpu-frames /private/tmp/t5-clear-state-s24/ci-clear-frames
```

The clear passes the state/compiler gates and reaches Vulkan instance
creation, which fails with `ERROR_INCOMPATIBLE_DRIVER`. No clear execution
or successful frame is claimed. The backend propagates a submit error;
trailing EOP labels are not fabricated. The harness finishes with status
`ok` (observation completed, not a rendering pass); the guest reports
`waited=180 prog-alive=1`. The final **stopped** diagnostics show
11 submits, 903 packets, ten errors, zero executed draws and empty state/
shader refusal maps. All ten observed draws are AUTO triangle lists with
three vertices and one instance. The first eight submit errors are printed, all Vulkan
instance failures; subsequent error detail is bounded by the existing log
limit. The frame manifest contains eight registrations and 74 unmapped
presenter errors (65 context 1 / output 0, nine context 2 / output 1), with
**zero saved images**. There is therefore no new frame colour or geometry
to report, and no claim that the old gray frames became black. Logs, IBs,
RAM and the manifest are under `/private/tmp/t5-clear-state-s24` only.

Run these in a real macOS session with Metal available, from this worktree:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop -- --ignored
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_compositor_clear_executes_with_ci_state -- --ignored
```

Then rebuild the backend (`RUSTC_WRAPPER= cargo build --offline
--manifest-path graphics/runtime/Cargo.toml --bin opgpu`) and rerun the S24
command with a fresh output root, e.g. `/private/tmp/t5-clear-state-supervisor`,
and corresponding frame directory. Inspect the frame manifest and images
outside git; report observed colours/geometry and counts. Admission alone
does not establish visible pixels or completion of the startup clear.

The optional buffer-only vertex-colour rectangles are deferred to their
separate bead: the required first clear GPU success could not be measured
here. Fetch subroutine calls, triangle strips, VINTRP interpolation and
blend `0x65010504` retain their existing named refusals. No 8e/8f shader
is approximated. The original proposed clear-state task above is now split
into this imported-image implementation and the separately owned PS4
console verification; full UI remains later work.

### op-bmr.13 git boundary

The implementation and this note are left uncommitted. `git add --` with
the explicit changed paths failed before staging:

```text
fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-draws/index.lock': Operation not permitted
```

No commit or push followed that failure. Suggested commit message:
`op-bmr.13: install pinned amdgpu CI CLEAR_STATE image`.
No bd command was run. Architecture/ADRs, tools/pins, tools/build/patches,
freebsd-src and graphics/third_party are unchanged. No Sony bytes or images
were added to git.

## Supervisor clear run and admission corrections — 2026-10-26

The supervisor committed op-bmr.13 as `958e721`. **MEASURED (supervisor
run, real macOS/Metal; log read by worker):**
`/private/tmp/t5-sup-s24/runs/sup-clear/opgpu-backend.log` ends with
5,305 submits, 1,692,346 packets, zero errors and zero executed draws.
The 4,164 AUTO triangle-list clears split into 2,543
`skipped_raster_state` and 1,621 `skipped_partial_shader_page` refusals;
the first 210 startup clears hit the latter. The remaining refusals are
22,733 images/8e and 7,594 unsupported draw classes (strips). Vulkan
initialization alone did not establish draw admission or pixels.

**MEASURED (worker, private IB decoding):** the complete saved prefix in
`opgpu-ibs/captures.jsonl` has 210 startup draws whose effective
`(PA_SU_SC_MODE_CNTL, PA_SC_AA_CONFIG, PA_SC_MODE_CNTL_0,
PA_CL_VS_OUT_CNTL)` is `(0x4, 0, 0, 0)`. The first later captured clear,
submit 283, `ib-0849.bin` at draw VA `0x1000000754`, has
`(0x240, 0, 0, 0)`. CLEAR_STATE words were taken from the pinned CI table;
SET_CONTEXT_REG and SET_UCONFIG_REG were applied in submission/IB order.
No nested IB packet occurs in that saved prefix. Scanning all 864 available
IB files named by `gpu-captures.json` finds one explicit SU write (`0x240`),
288 AA writes (all zero), 288 SC mode-0 writes (all zero) and 211 VS-output
writes (all zero). The bounded bytes do not establish every later draw's
effective state, so these are not claimed as all 2,543 raster refusals.
No IB bytes are stored here.

The old logs contain no MAP entry metadata at the partial-page refusal,
and this supervisor run has no `draw-frame.opgpdump`. Its guest trace
records ioctls/IBs, not a historical protocol MAP table. The exact offending
VA/size/attributes therefore cannot be recovered reliably from those
artifacts. No value is inferred from a shader pointer or a later procstat.

### Diagnostics

Every refusal now emits its effective input values once per diagnostic
class, including the four raster words in hexadecimal, draw kind/count/
initiator/instances, stage words and shader addresses/RSRC, target/depth/
blend/IO, viewport/scissor, unknown fields and missing register names.
Raster classes distinguish changed offending values without multiplying
logs for inactive stale index bases or moving viewports. Sample-location/
mask refusals also report their raw registers. Shader CFG/launch/compiler
errors retain their exact error detail, rather than losing it behind a
reason whose first eight examples already printed.

Partial MAPs are now supported. Their audit messages include
`MAP va=... size=... attr=... backing=... backing_offset=...`; mirror-budget
refusals include the MAP metadata too. Refusal detail is bounded to 256
classes, with an explicit full-catalogue message; counts continue without
a cap. A separate 128-entry subpage MAP catalogue cannot consume the
refusal catalogue. The existing shader inventory still names instruction
features for image/LDS/unsupported shader classes.

### Exact fragmented MAP mirror

`graphics/runtime/src/mirror.rs` replaces the context-wide alignment veto.
Every readable MAP fragment is copied through `Mappings::read` at its
actual offset in its 16-KiB guest page. Adjacent fragments share a mirror
page, including fragments backed by different offsets/IDs. Unreadable
fragments are never copied. Holes remain inaccessible; no MAP is rounded
out to grant permissions. Read-only aliases are copied coherently for this
shader slice, which still refuses stores and atomics.

The standard 8d root and first 32-KiB half of each L2 table retain their
layout. Each L2 now has a second 32-KiB half: one coverage-bitmap pointer
per page. Zero means fully readable; a partial page points at a 2-KiB
bitmap with one bit per readable byte. The graphics ABI performs the 8d
walk **and** checks all four bytes of the requested aligned word before
returning a device address. The existing HostAbi contract translates an
aligned 32-bit word, including for byte/short instructions that use a
containing word; the coverage test follows that contract and never grants
access to a protected containing-word byte. No core recompiler memory
semantics are changed.

Root/table fallback reads stay within allocated memory; missing tables,
missing pages, non-40-bit VAs and protected words return address zero and
produce the existing shader memory fault. Only READ is granted in the
shader mirror even for a writable MAP. The 128-MiB mirror budget remains;
extra L2 halves and partial-page bitmaps count against it. A future large
context may still need reachability tracking/caching, but an unrelated
unaligned entry alone no longer vetoes a draw. The mirror is rebuilt for
each draw, so ATTR and UNMAP are reflected immediately. Guest writeback
and EOP ordering are unchanged, including withholding labels on faults.

### Raster semantics admitted

Field definitions are READ from Mesa's MIT `src/amd/registers/gfx7.json`,
already used by the drawstate catalogue. The observed SU value `0x240`
sets FRONT_PTYPE=BACK_PTYPE=triangles while POLY_MODE=disabled: those
type fields are inactive. Both this case and enabled dual-mode
triangle/triangle use filled Vulkan triangles. CULL_FRONT/BACK and FACE
are passed directly to Vulkan's front/back cull mask and winding selector;
no fixed-function vertex-fetch substitute is introduced.

The no-interpolant direct-triangle slice also admits PROVOKING_VTX_LAST /
PERSP_CORR_DIS (no PS parameters to change), MULTI_PRIM_IB_ENA (non-indexed
draw), and SC mode-0 line-stipple/work-routing bits that have no pixel
effect for filled, side-effect-free triangles. VPORT_SCISSOR_ENABLE uses
the existing effective viewport scissor. Zero AA sample/exposed counts
encode one sample. Enabling MSAA in that single-sample case requires
known centered sample-0 locations and enabled parity masks; a shifted
sample or disabled mask is a named refusal. Centroid/distance/detail
controls cannot change this one-sample PS with no interpolants.

Real unsupported effects are named separately: non-fill/asymmetric
polygon modes, polygon offsets, vertex window offsets, multisample
counts, non-centered single-sample locations/masks, VS clip/cull/misc/
layer/viewport/kill outputs, and unknown bits. All four raw raster words
remain in every refusal detail. Images/8e, LDS/8f and strip/fetch-call/
interpolation/blend work retain their existing boundaries.

### Measured PS4 override and other source facts

**MEASURED (retail PS4, mesa-ps4 report; READ by worker):**
`ps4-mesa-docs/docs/HANDOFF.md:483`, section
"CLEAR_STATE does not cover PA_CL_NANINF_CNTL here", reports eleven
RADV-written controls matching exactly and eight of nine RADV-omitted
registers matching the defaults. PA_CL_NANINF_CNTL instead read
`0x8b47008d`. Source checkout commit
`577c4b70633d79a3ab4adb085561b38037b5ed25`, file SHA-256
`684139d7dc49f5b3b761cdff1bdbbc28d2405700fbe92849b19269ed4e4402ac`.

`graphics/pm4/src/clear_state_ps4.rs` applies exactly that one measured
word over the unchanged amdgpu data. Context offset `0x208` means absolute
DWORD register `0xa208`, byte `0x28820`. Runtime contexts install this
PS4 image, applying it only on actual CLEAR_STATE; explicit replacement
images still replace it completely. The rest of the CI image remains
READ (amdgpu) / ASSUMED (PS4); the measurement does not verify all 885 words.
Reserved bits are preserved without invented semantics. Defined set bits
include VTE_XY_INF_DISCARD, VTE_W_INF_DISCARD, VTE_0XNANINF_IS_0 and
VTE_W_RECIP_NAN_IS_0. This executor has **no explicit VTE NaN/Inf discard
or conversion model**; it records the value and diagnostic, and its
existing homogeneous depth conversion is unchanged. Finite captured
clear vertices do not validate non-finite exports.

Additional relevant READ sources at mesa-ps4 commit
`fbae286fd75643f0ee99bfcd7d102f675cfd6996` (both files clean):

| Source | Evidence relevant to these draws |
| --- | --- |
| `src/amd/common/ac_orbis_drm.c:4667–4692` | The clear-state readback probe's eleven controls and nine omitted registers; eight matches require no additional override |
| `src/amd/common/ac_orbis_drm.c:6404–6440` | Reports measured eight pipes, 256-byte pipe interleave, bank interleave one; flags shader-engine topology as uncited and the 2-KiB row-size premise as an assumption |
| `src/amd/common/orbis_tile_tables.h:4–23` | Records eight-pipe table selection, captured PIPE_CONFIG=12 and the stronger branch-derived 2-KiB row-size argument; gives tile 10 `0x02000310` for display surfaces |

The existing `Tables::liverpool(RowSize::Kib2)`/AddrLib layout uses that
eight-pipe display model. These sources do not justify inventing missing
PA_SC_RASTER_CONFIG words or a shader-engine count. Their row-size
comments differ in strength, so this task keeps the existing tiling choice
and evidence boundary; it adds no topology override or environment policy.
The two Mesa file SHA-256 values are respectively
`8428b8d58f1883a77b2997bc8231215eff7cca338109ea888c1ee7783a115e98`
and `94fc7c1243eb4fa32bcb24f4cce3c36a70c7a1b5a6a90722077878689afac116`.
These checkouts are read-only sources, not build dependencies.

### Validation and supervisor command

**MEASURED (worker, CPU):** PM4 tests (71), runtime tests (56), both
clippy checks (`--all-targets -- -D warnings`), and backend build pass.
The two private CPU tests also pass with the older private startup dump:
`private_compositor_ci_state_is_complete_and_admitted` and
`private_compositor_shaders_validate_and_unknown_cp_state_is_refused`.
Native and register-array SPIR-V validate with the extended memory ABI.
Unit coverage includes exact partial bytes, holes, write-only neighbours,
adjacent fragments/backing offsets, aliases/context isolation, the top
40-bit page, revocation, mirror budgeting, diagnostic values/classes,
captured raster values, cull/face selectors, real unsupported raster
effects, and the single measured CLEAR_STATE override/replacement.

No Vulkan or S24 execution was attempted in this worker turn, as requested.
These ignored tests are ready for real macOS:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws partial_maps_reach_pixels_and_protected_word_withholds_eop -- --ignored
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws raster_culling_and_face_select_the_actual_triangle -- --ignored
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_compositor_clear_executes_with_ci_state -- --ignored
```

From this worktree, run the built backend with a fresh private output root:

```sh
RUSTC_WRAPPER= cargo build --offline --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-sup-draw-fixes-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-sup-draw-fixes run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label clear-map-raster --wait 180 \
  --module /private/tmp/t5-scanout-modules/orbis/orbis.ko \
  --opgpu-draws --opgpu-module /private/tmp/t5-scanout-modules/opgpu/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/debug/opgpu" \
  --opgpu-frames /private/tmp/t5-sup-draw-fixes/frames
```

Use the final stopped counters and new refusal/MAP details, and inspect
private frame files for observed colours/geometry. No pixel outcome is
predicted as measured. This turn deliberately stops before optional
rectangle work or a GPU run. No architecture/ADR, pins, patches,
freebsd-src, third-party link, Sony image/IB data or bd state is changed.

The correction is uncommitted: staging the explicit changed paths again
failed with `Operation not permitted` creating
`/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-draws/index.lock`.
No commit or push followed. Suggested commit message:
`Fix clear draw admission for fragmented MAPs and inactive polygon state`.

## First executed firmware submit: completion deadline — 2026-10-26

The supervisor committed the widening as `001aa1b`.
**MEASURED (supervisor run, real macOS/Metal, reported 2026-10-26):**
all six ignored tests in `graphics/runtime/tests/draws.rs` **PASS**, with
`OPGPU_DRAW_FRAME` set for the private capture:

- `direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop`
- `partial_maps_reach_pixels_and_protected_word_withholds_eop`
- `private_compositor_ci_state_is_complete_and_admitted`
- `private_compositor_clear_executes_with_ci_state`
- `private_compositor_shaders_validate_and_unknown_cp_state_is_refused`
- `raster_culling_and_face_select_the_actual_triangle`

This includes four GPU checks and two private CPU checks. In particular,
the captured clear executed, changed the guest surface to transparent
black, preserved padding and produced six label events in replay. These
are supervisor measurements of `001aa1b`, not worker GPU reruns or a pass
of the stronger event-order assertions added below.

### Diagnosis from the live run

**MEASURED (supervisor run; artifacts read by worker):**
`/private/tmp/t5-sup-draw-fixes/runs/clear-map-raster/opgpu-backend.log`
finishes with one executed draw, one submit, 98 packets, zero backend
errors and 1,733,653 us of execution. All six EVENT_WRITE_EOP packets and
both ACQUIRE_MEM packets were processed. The guest trace instead reports
the first GC SUBMIT ioctl returning errno 60 (`ETIMEDOUT`) after
**1,002,591 us** of execute/completion wait. `console.log:396` states:

```text
opgpu0: transport dead (runtime completion timeout); requests fail ENXIO until dev.opgpu.0.reset=1
opgpu: quarantined GPU pages after unconfirmed revocation
```

`trace.txt:32444–32466` shows that timeout, the failed GC ioctl, and DCE
operations starting to fail with ENXIO at the same point. `final.txt`
shows GnmCompositor PID 1430 alive in kqueue with no second submit;
`terminal.txt` later reports ShellUI's `sceCompositorInitWithProcessOrder`
failure `0x80d40009` and repeated SIGSEGV. No Sony userspace disassembly or
console run was used to assign an internal meaning to that error code.

The saved first three IBs have identical sizes (144, 1024, 880 bytes),
98 packets and the same draw/EOP signature in this run, `sup-clear`, and
the real no-draw r98 capture. Every label is an eight-byte system-clock
write (data_sel=4); only the last requests an interrupt:

| Order | Position | Label VA | int_sel |
| ---: | --- | --- | ---: |
| 1 | before draw | `0xff8000600` | 0 |
| 2 | before draw | `0xff8000500` | 0 |
| 3 | before draw | `0xff8000610` | 0 |
| 4 | after draw | `0xff8000618` | 0 |
| 5 | after draw | `0xff8000508` | 0 |
| 6 | after draw | `0xff8000608` | 2 |

These are register/packet statistics and addresses; no IB bytes are in git.
The true no-draw run at `obj/s24/runs/r98-nodraw/trace.txt:29569–29571`
reports first-submit execute/completion 1,200 us, then success and further
submits. The comparison run `sup-clear` uses draws mode with all draws
refused, so its synchronization behavior is effectively no-draw; its
first execute/completion wait is 432,789 us, followed by ioctl success and
thousands of later submits. First export/MAP transport is about 25 ms /
758–781 ms in these runs and happens **before** the SUBMIT execution wait.
The failed run's 760,878-us MAP transport is not part of its one-second
SUBMIT deadline.

**READ / causal inference from source and timing:** the runtime does not
return out of the submit after a successful draw. Its draw branch returns
from the *packet handler* to the IB walker; the walker executes the
remaining packets and `Runtime::submit` appends SUBMIT_COMPLETE only after
all IBs. `Run::label` stores/publishes each label through MAPs at its proper
packet position. Thus the first three labels fence preceding work; the
last three fence the completed synchronous draw. Live `Session::command`
buffers those six events until submit execution returns, then frames them
in the same order, followed by completion, using the ordinary event path.
There is no special draw ACK or label suppression path.

The guest `opgpu_transport_call` used the same **1,000-ms** deadline for
control commands and GPU SUBMIT. It expired before the runtime returned,
marked the device dead and cleared `sc->active`. `opgpu_receive` drops
later labels/completion as stale when the active receiver is gone; the
last selector-2 callback can no longer post the owner's -14/0x41 kevent.
The normal-verbosity live log does not individually trace those late RX
events, so their exact arrival instants are not claimed as measured.
The code/timing inference is reproduced by the CPU regression below.
This is a transport deadline failure, not evidence that the backend
permanently blocked its queue or skipped EOP handling.

The 1.733653-s backend total does not identify pipeline compilation alone:
it includes device setup, translation, mirrors/transfers, pipeline/GPU work
and CPU detile/retile. New bounded timing lines separate those phases on
the first four successful draws. `vk_draw_us` still includes pipeline
creation, GPU execution and readback; it is not a pure compiler timer.

The unmapped scanout VA `34393010176`, length 8,294,400, belongs to
**context 1 / SysAvControl output 0**, not the context-2 clear target.
It occurs before the clear and also in the earlier no-draw observations.
The frame manifest has eight registrations, 14 context-1 unmapped errors
and no saved images. The presenter errors do not become submit faults;
they do not explain the measured GC timeout. This task does not fabricate
a SysAvControl mapping or claim a live visible frame.

### Fix, regression and remaining measurement boundary

The fix is in the guest transport, `kernel/sys/dev/virtio/opgpu/opgpu.c`:
GPU SUBMIT uses a separate bounded **60,000-ms** execution/completion
budget. `dev.opgpu.0.submit_timeout_ms` controls it (range 1–60000).
Control commands, benchmarks and FLIP keep the existing 1,000-ms
`timeout_ms` default. The separate default is a global **host-runtime
policy** allowing cold compilation and transfers, not a measured PS4
watchdog or per-game workaround. It retains the synchronous owner and
callback until completion; it does not acknowledge unfinished work,
reset the deadline on labels, suppress errors or write fences early.
The Vulkan leaf's existing five-second fence wait is unchanged.
Expiry/detach still fails closed, retains busy descriptors, and uses the
existing dead-transport/quarantine path for unconfirmed work.

`tests/orbis/test_opgpu_batch.py` compiles the production transport call
**and** RX function with host ring/clock primitives under ASan/UBSan.
Its mock GPU finishes at 1,733,653 us without a wall-clock sleep. It
requires all six label callbacks in order, exactly one interrupt selector,
and only then SUBMIT_COMPLETE. The same scenario with the old one-second
SUBMIT budget returns ETIMEDOUT and drops all seven late events as stale.
A >60-second mock hang remains bounded; delayed MAP/control requests keep
the short deadline. `test_opgpu_events.py` also drives six events through
the production RX and GC callback, checking exactly one owner 0x41
kevent before completion, alongside the existing duplicate/epoch/owner
cases.

The existing ignored captured-clear GPU test now additionally asserts
exactly seven events: all six VAs/widths/selectors in the table, in order,
followed by the matching SUBMIT_COMPLETE. Its executed-draw and pixel /
padding checks remain. The earlier synthetic GPU test already checks
writeback visibility at EOP. No mock shader or rendering shortcut was
added to production.

Normal live logs now include the first eight submits' generated label
tuples and completion status. These report event generation, not a new
wire ACK. They allow the next run to distinguish missing runtime events
from guest receive/deadline failures without unbounded per-packet output.

**MEASURED (worker, CPU):** all three `test_opgpu*.py` host tests pass,
including the new deterministic deadline and six-EOP callback cases.
All 56 default runtime tests pass, clippy (`--all-targets -- -D warnings`)
passes, and the backend builds. The current guest modules compile/link
against the repository's captured pinned kernel flags via:

```sh
python3 tests/vhost/build_nodraw.py --out /private/tmp/t5-submit-completion-modules
```

Only the output directory was written; FreeBSD source, pins and build
patches are unchanged. Module SHA-256 values:

- `opgpu/opgpu.ko`: `8169c200fb5c9d17325ed1e6b2fc8e8d9b6d2f66e36d8b711ae314f8c813be7e`
- `orbis/orbis.ko`: `0f8699e8245b1a39f6c3f9d4f1e01f7764391153036c03b8ece1700806beb10b`

No Vulkan/S24 execution was attempted by this worker. In the supervisor's
real macOS session, rerun the strengthened captured-clear test with the
private fixture and run S24 using **the newly built transport module**:

```sh
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_compositor_clear_executes_with_ci_state -- --ignored
RUSTC_WRAPPER= cargo build --offline --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-sup-submit-completion-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-sup-submit-completion run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label submit-deadline --wait 180 \
  --module /private/tmp/t5-submit-completion-modules/orbis/orbis.ko \
  --opgpu-draws --opgpu-module /private/tmp/t5-submit-completion-modules/opgpu/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/debug/opgpu" \
  --opgpu-frames /private/tmp/t5-sup-submit-completion/frames
```

Completion evidence is a successful first GC ioctl, the six generated
labels plus completion, further submits, and no dead-transport message.
The new draw-phase timings can identify the dominant cost. Rendering rate,
ShellUI recovery and resulting frames remain **unmeasured for this fix**.
Architecture/ADRs, Sony data, console access and bd state are untouched.

The fix is left uncommitted: staging the explicit changed paths failed
creating the worktree's `index.lock` with `Operation not permitted`.
No commit or push followed. Suggested commit message:
`Keep GPU submit receiver alive through bounded runtime completion`.

## Supervisor S24 run after the SUBMIT deadline fix (2026-10-26)

**MEASURED** (macOS session with Metal, `/private/tmp/t5-sup-submit-completion/runs/submit-deadline`,
180 s, `--opgpu-draws`): status ok; 2,648 submits, 0 errors; **9 draws executed** on the GPU;
refusals `skipped_images_8e` 11,879, `skipped_draw_class` 3,976, `skipped_shader_mirror_budget`
1,738, `skipped_viewport_clip` 2; longest submit 1.90 s. GnmCompositor keeps submitting and ShellUI
no longer fails `sceCompositorInit` (no Mono fatal in `terminal.txt`). All 166 captured scanouts are
uniform `#000000`: the executed compositor clear writes its captured colour (0,0,0,0) over the
previous CPU-visible `#111111`, i.e. the presented pixels now come from GPU execution. Nothing else is
visible yet: the UI rectangles are refused by class (fetch calls/strips/interpolation/blend), by 8e
images, or by the 128 MiB mirror budget.

## Review findings and fixes

2026-10-26, op-xe1.6, worker corrections on `t5/draws`. The six independent
review findings are addressed at the executor/ABI/Vulkan boundaries below.
Earlier S24 counts and supervisor GPU passes above describe their original
revisions; they do not validate these changes.

1. **Unconfirmed fence completion (P1).** The five-second Vulkan fence wait
   remains bounded. Any unsuccessful wait, including TIMEOUT or device loss,
   moves the image/pipeline/command/fence and upload owners into a
   `ManuallyDrop` quarantine and terminates the runtime with
   `fatal_gpu_unconfirmed_completion` (exit status 70). The caller still owns
   the device-address mirror heap, device and loader on its stack. Exit does
   not unwind those owners, destroy executing resources, run driver teardown,
   return to packet walking or admit another draw. Submission errors take the
   same fail-stop boundary, since device loss can leave execution uncertain.
   `Objects::drop` also
   fail-stops if an unexpected unwind reaches an in-flight object. Both
   former `device_wait_idle` calls are removed. This deliberately chooses
   runtime termination rather than attempting recovery on an unconfirmed
   queue. It does not claim that a driver or OS can recover a hung GPU.
   CPU subprocess regressions inject TIMEOUT and ERROR_DEVICE_LOST at the
   production completion boundary, require the named fatal exit, and reject
   resource-destructor execution; successful completion releases ownership
   normally. No actual GPU hang was induced.

2. **ADD_TID_ENABLE and virtual lanes (P1).** A default-preserving
   `HostAbi::buffer_live` hook receives the actual runtime V# before each
   MUBUF/MTBUF access. The graphics ABI checks descriptor word 3 bit 23 and
   records `skipped_graphics_ADD_TID_ENABLE` when the live instruction uses
   ADD_TID. It also terminates that shader invocation before the unsupported
   load can feed a fabricated value into later addresses. The hook covers
   user-SGPR, constructed and dynamically loaded descriptors without tracking
   their origins; compute ABIs retain their real-lane behaviour. A completed
   GPU draw with this flag withholds the entire guest target writeback and
   returns a counted refusal, so the IB walker continues to later EOPs.
   The interpreter regression compares three real active lanes with virtual
   zero: identical v0=0 inputs fetch three different authored positions with
   ADD_TID, versus three copies of vertex zero without it. Both inline and
   scalar-loaded V# cases are checked and compiled through native/spill
   `spirv-val`. The ignored GPU regression requires the named refusal,
   unchanged target and the later label/interrupt, with ADD_TID-off controls.

3. **Colour-target endian (P1).** The state gate refuses every nonzero
   CB_COLOR0_INFO.ENDIAN with `skipped_CB_COLOR0_INFO_ENDIAN`, before shader
   reads or device creation. LOAD, channel masking and writeback therefore
   cannot silently interpret endian targets as ordinary BGRA. CPU tests cover
   all three nonzero encodings, masks 1/2/4/8/5/15, the authored unequal-channel
   shader colour, and unequal initial destination channels. The full target
   remains unchanged and EOP still publishes its label and selector-2 event.
   Endian LOAD/writeback support remains unimplemented.

4. **Empty draws and admission order (P2).** Zero count or zero instances
   returns `skipped_empty_draw` first. Stage/class and fixed-function refusals
   precede both diagnostic inventory and executable shader reads. CPU tests
   submit NUM_INSTANCES=1 / DRAW_INDEX_AUTO count=0 / EOP with no shader
   registers or mappings, and require the label store, interrupt selector and
   completion in both draws and no-draw modes. Zero instances, unsupported
   initiator and missing state also preserve those events without shader
   mappings. A genuinely admitted shader with unavailable memory still
   faults. Diagnostic shader inventory now covers only draws that survive
   class/state admission; refusal precedence and live counters can therefore
   differ from the historical S24 image-first counts above.

5. **PA_CL_NANINF_CNTL (P2).** Defined VTE discard/conversion semantics are
   still unimplemented; the measured word `0x8b47008d` is retained unchanged.
   The graphics ABI classifies exported POS0 components by integer exponent
   bits and checks reciprocal W, projected XYZ and the homogeneous depth
   remap. It conservatively refuses nonfinite values, zero/denormal W and
   reciprocal underflow (including host FTZ), using
   `skipped_PA_CL_NANINF_CNTL_nonfinite_position`. A flagged invocation sends
   only a safe finite position to Vulkan; the entire target is withheld from
   guest memory after the fence. This is an explicit admission boundary,
   not an implementation of the register through Vulkan's NaN behaviour.
   GPU tests cover NaN, both infinity signs, W NaN/Inf, both signed zeros,
   minimum subnormal W, reciprocal underflow and finite reciprocal with
   overflowing X/W. Only one vertex is changed, so a single bad invocation
   must veto publication. These GPU outcomes await the supervisor run.

6. **Specific winding/cull oracle (P2).** The culling regression now requires
   the exact surviving mode for every combination of FACE, CULL_FRONT and
   CULL_BACK, both vertex orders and both viewport Y signs (32 draws).
   Expected faces come from authored positions transformed to window
   coordinates and an independent signed-area calculation, following the
   [Khronos polygon winding definition](https://github.khronos.org/Vulkan-Site/spec/latest/chapters/primsrast.html#primsrast-polygons-basic).
   For the original vertex order and negative Y viewport, FACE=0 with
   CULL_FRONT must produce zero pixels and CULL_BACK must preserve the
   unculled coverage. Reversing vertices or the Y sign reverses that result;
   reversing both restores it. Swapped front/back modes can no longer pass.

**Intended fault/refusal and label contract:** a real GPU/shader memory fault
or host MAP/backing fault deliberately aborts the packet walk. Pixels from
that draw are withheld, later labels/interrupts and SUBMIT_COMPLETE are not
published, and labels already published before the fault remain visible.
The protected-word branch of
`partial_maps_reach_pixels_and_protected_word_withholds_eop` relies on this
contract. An unconfirmed host fence instead takes the fatal exit described
above. An unsupported-feature **refusal is not a submit fault**: it leaves
pixels unchanged, returns to the ordinary IB walker, and never skips later
labels or their interrupt selectors. Runtime refusal bits occupy the two
high bits of the owned status word and are excluded from wave-fault checks;
actual program-fault bits retain priority if a real fault is also reported.
No failed draw is acknowledged as executed and no label is invented early.

**MEASURED (worker, CPU):** runtime suite: 59 pass, 9 ignored (including
private-data tests); Vulkan lifecycle suite: 2 pass; compiler refusal suite:
7 pass; the buffer-rule named-error regression also passes. The backend
builds. Native and register-array graphics modules, including dynamically
loaded ADD_TID descriptors, pass `spirv-val --target-env vulkan1.1`. Runtime
and Vulkan clippy with `--all-targets -- -D warnings` pass. Shader-validation
temporary names now include a per-process counter, so parallel tests cannot
overwrite or remove one another's SPIR-V files.

No Metal/Vulkan, S24, console or private capture execution was performed in
this worker turn. The following exact commands run all six GPU regressions
in the supervisor's Metal session; failures are not converted to skips:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws add_tid_descriptors_refuse_before_pixels_and_preserve_eop -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws nonfinite_positions_and_reciprocals_refuse_before_pixels_and_preserve_eop -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws raster_culling_and_face_select_the_actual_triangle -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws partial_maps_reach_pixels_and_protected_word_withholds_eop -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop -- --ignored --exact
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_compositor_clear_executes_with_ci_state -- --ignored --exact
```

CPU reproduction:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/vulkan/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn-spirv/Cargo.toml --test errors
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn-spirv/Cargo.toml --test buffer_rules named_errors -- --exact
RUSTC_WRAPPER= cargo build --offline --manifest-path graphics/runtime/Cargo.toml --bin opgpu
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/runtime/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/vulkan/Cargo.toml --all-targets -- -D warnings
```

Architecture/ADRs, bd state, pins/build patches and freebsd-src are untouched.
All added shader/IB/colour inputs are authored synthetic fixtures; no Sony
bytes or images were added.

The authorized commit could not be staged: `git add` of the seven changed
paths failed with `Operation not permitted` creating
`/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-draws/index.lock`.
Changes are left uncommitted; no commit or push was performed. Suggested
commit message: `Fix T5 draw review findings and preserve refusal labels`.

## Verification review round 2

2026-10-26, op-xe1.6, branch `t5/draws`, correcting review of `b8df018`.
The earlier round's stderr diagnostic and generic-owner subprocess test did
not establish safe termination with a blocked or broken stderr. The changes
and measurements here supersede that claim.

**A / P1 — fatal teardown.** `fatal_in_flight` now calls `libc::_exit(70)`
directly. There is deliberately no diagnostic write, formatting, allocation,
Rust stderr lock, flushing or exit-handler invocation. Status 70 identifies
`fatal_gpu_unconfirmed_completion`; a named stderr line is no longer part
of the contract. The failed submission's owners remain in `ManuallyDrop`,
and the outer caller-owned device-address heap, device and loader remain
alive until immediate process termination. The emergency in-flight
`Objects::drop` uses the same boundary. No driver destructor, unwind,
packet continuation or further draw admission runs first.

The CPU subprocess regression now instantiates the real `Objects`, `Vk`
and caller-owned `Buffer` types using typed ash function tables, without
loading a driver. The real Buffer destructor's driver callback exits 99 if
reached. Children exercise TIMEOUT and ERROR_DEVICE_LOST at the production
completion/quarantine boundary, plus the actual in-flight `Objects::drop`
branch. Each is tested with fd 2 closed, a pipe with no readers (EPIPE),
and a completely full blocking pipe whose reader stays open and undrained.
The parent fills the pipe to EAGAIN before restoring blocking mode, polls
each child for at most five seconds, and kills/reaps a hung child before
failing. All nine children must exit 70. This tests actual teardown guards
and outer heap ownership; only the driver and completion result are
simulated. Successful completion still releases ownership normally.

**B / P2 — vertex conversion.** The production state gate now requires
PA_SU_VTX_CNTL (`0xa2f9`) explicitly and admits only `0x2d`:
PIX_CENTER=1, ROUND_MODE=2 (round-to-even), QUANT_MODE=5 (16.8 fixed point,
eight fractional bits). The [AMD CIK register reference, PA_SU_VTX_CNTL](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/programmer-references/CIK_3D_registers_v2.pdf)
specifies the half-pixel X/Y addition for PIX_CENTER=0 and the coordinate
rounding/quantization fields. Other encodings are refused rather than
silently using Vulkan's default coverage:

- `skipped_PA_SU_VTX_CNTL_PIX_CENTER` for PIX_CENTER=0;
- `skipped_PA_SU_VTX_CNTL_ROUND_MODE` for modes 0, 1 and 3;
- `skipped_PA_SU_VTX_CNTL_QUANT_MODE` for every mode other than 5;
- `skipped_PA_SU_VTX_CNTL_missing` or `_bits` for missing or reserved state.

These checks precede shader reads and device creation; diagnostics now
include the register value. The synthetic fixture explicitly authors
`0x2d` instead of leaving the input unexamined. CPU tests cover every
unsupported rounding and quantization encoding, missing state, PIX_CENTER=0
and a reserved bit, requiring unchanged target bytes and the later EOP
label, selector-2 interrupt and SUBMIT_COMPLETE.

The new ignored GPU test `fractional_y_edge_checks_both_pixel_centers`
uses authored vertices with a horizontal edge at window Y=10.25. For
PIX_CENTER=1, it requires exact pixels at X=4 in rows 0–19: rows below 10
unchanged, row 10 onward coloured. PIX_CENTER=0 would move the edge to
10.75 on GCN; the test instead requires its named refusal, the entire
unchanged destination and the normal later events. This is the explicit
refusal option requested by review, not an implementation claim for that
mode or for alternative coordinate quantization.

**C / P2 — colour rounding.** CB_COLOR0_INFO bit 18 is now checked before
shader reads or device creation. Mode 1 returns
`skipped_CB_COLOR0_INFO_ROUND_MODE`. AMD's
[GFX7 enumeration](https://github.com/torvalds/linux/blob/master/drivers/gpu/drm/amd/include/asic_reg/gca/gfx_7_2_enum.h)
identifies mode 0 as ROUND_BY_HALF and mode 1 as ROUND_TRUNCATE. Truncation
is unimplemented; Vulkan's nearest UNORM conversion cannot be admitted as
its substitute. CPU tests require the named refusal with unchanged pixels
and preserved EOP/completion. The ignored GPU test
`colour_rounding_checks_both_round_modes` checks the authored PS's R=0.5:
mode 0 must execute and write BGRA `[0,255,128,255]` at a known interior
pixel; mode 1 must refuse and preserve the entire target, including R=17,
with later label/interrupt/completion intact. It cannot silently publish
128 for the mode that would require 127.

### Captured register values and impact

**MEASURED (read-only private capture analysis):** walking saved IB packets
in `opgpu-ibs/captures.jsonl` order, with separate per-context shadows,
finds only PA_SU_VTX_CNTL=`0x2d` and CB_COLOR0_INFO=`0x8828` at every
recoverable draw in these directories:

| Private run | Saved IB files | Recoverable draws with both values |
| --- | ---: | ---: |
| `/private/tmp/t5-sup-submit-completion/runs/submit-deadline` | 1,254 | 19 |
| `/private/tmp/t5-draws-s24/runs/draw-admission` | 768 | 256 |
| `/private/tmp/t5-draws-s24/runs/draw-admission-final` | 806 | 239 |
| `/private/tmp/t5-draws-s24/runs/draw-inventory-final` | 770 | 255 |
| `/private/tmp/t5-draws-s24/runs/final` | 809 | 237 |
| `/private/tmp/t5-draws-s24/runs/inventory` | 776 | 253 |

Every observed write to `0xa2f9` is `0x2d`; every observed write to
`0xa31c` is `0x8828`. Thus the captured colour ROUND_MODE is **0**, and
none of these draws is blocked by the new refusals. Backend inventory
logs also report only colour info `0x8828`, including the eight shader/state
classes in `final` and `draw-inventory-final`. The strengthened private
startup admission test asserts both register facts and passes without a
GPU. This evidence supports retaining the observed default and refusing
the unused alternatives. It is a bounded capture result: all runs except
`draw-admission` have one incomplete final packet, and later IBs without
saved bytes cannot establish register values or coverage. No shader or
image bytes were copied into the repository.

### Validation and exact GPU commands

**MEASURED (worker, CPU):** runtime suite 60 pass / 11 ignored; Vulkan
lifecycle suite 2 pass (including nine fatal subprocess cases); the private
startup admission test passes separately. Runtime and Vulkan clippy with
`--all-targets -- -D warnings` pass, and the `opgpu` backend builds. The
two new GPU tests compile as part of the runtime suite. No Metal/Vulkan
execution, S24 rerun or console run was attempted. The previously reported
314-check gate was not rerun; a full gate invokes kernel build/patch work
outside this turn's authorized scope.

Run these exact commands in the supervisor's Metal session; a device or
pixel failure is a test failure, not a skip:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws fractional_y_edge_checks_both_pixel_centers -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws colour_rounding_checks_both_round_modes -- --ignored --exact
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_compositor_clear_executes_with_ci_state -- --ignored --exact
```

CPU reproduction:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/vulkan/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_compositor_ci_state_is_complete_and_admitted -- --ignored --exact
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/vulkan/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/runtime/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo build --offline --manifest-path graphics/runtime/Cargo.toml --bin opgpu
```

Architecture/ADRs, bd state, tools/pins, build patches and freebsd-src are
untouched. All new GPU inputs are authored synthetic geometry/colour/ISA.

The authorized commit was attempted. `git add` of the six changed files
failed creating
`/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-draws/index.lock`
with `Operation not permitted`. Changes remain uncommitted; no push was
attempted. Suggested commit message:
`Fix T5 verification teardown and raster admission gaps`.

## Supervisor decision on the remaining B/C review points (2026-10-26)

The round-2 verification confirms A fixed and the named refusals for B/C, and notes that the admitted
values still depend on host Vulkan behaviour: subpixel precision of viewport/rasterisation is
implementation-defined, and Vulkan only recommends round-to-nearest for UNORM conversion while GCN
specifies 16.8 fixed point with round-to-even (`PA_SU_VTX_CNTL = 0x2d`) and add-half-then-truncate
(`CB_COLOR0_INFO.ROUND_MODE = ROUND_BY_HALF`). Bit-exact GCN rasterisation and colour conversion
cannot be enforced through Vulkan fixed function. **Decision (supervisor):** accept these as a
documented host deviation of at most one LSB per channel and edge-pixel coverage differences, in the
same class as the host float rules of chapter 09 (port 8a/S21), with the MoltenVK results of the
GPU tests above as the measured behaviour on the M5 Pro. Exactness is to be checked by differential
frame tests against console captures once textured frames exist; a measured mismatch that changes
visible output becomes its own bead. Risk map row added in chapter 15.
