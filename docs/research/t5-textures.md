# T5 compositor textures — op-xe1.9

2026-10-26, `t5/rects`, parent `a1aa817` rebased over main `245bfc8` (port 8e).
Read `CLAUDE.md`, architecture README/chapter 09, `t5-draws.md`,
`t5-rects.md` and `port-8e-images.md`. No architecture/ADR, beads, prohibited
build/source directories or console operations. New ISA streams, descriptors
and pixel data in tests are authored; private firmware bytes remain under
`/private/tmp`. Labels below distinguish measurements from code/source reading.

## Interpolation correction first

**MEASURED (CPU):** the two remaining Metal failures share the P1/P2 fixture.
Its `v_mov` encoded integer 1 as the FP16 alpha input. The interpreter
produces alpha half zero: blending preserves destination 17 instead of the
opaque R/G values in the oracle. Inline float 1.0 fixes that instruction;
no tolerance changed. The independent CPU check requires packed alpha
`3c00` and analytic R/G RTZ halves for unit/nonunit W. Pixel diagnostics
precede the original GPU assertions. The flat-last assertion already passed
in the supervisor run; the failure was in the subsequent shared linear test.
See the appended correction in `t5-rects.md`. Metal must confirm the rerun.

## Runtime image path

**READ (implementation):** DrawEngine now supplies GraphicsAbi with port
8e `Bindings` for each MIMG site. `textures.rs` follows scalar descriptor
loads, supported scalar integer construction and SGPR moves through the
forward CFG. It starts only with launched user SGPRs; unknowns remain
unknown, and CFG joins retain equal known words. Calls/relative-register
construction and unresolved descriptors remain named refusals. A memory
fault in a definitely reached scalar load remains a real fault. A possible
fault behind an unresolved branch is a named conditional-discovery refusal,
not a fabricated execution of that branch.

`Resource::new` / `Sampler::new` provide the existing 8e admission and precise
reason strings. There is no slot-identity binding: each MIMG still loads its
actual SGPR T#/S# and compares all descriptor words with its catalogue.
A changed descriptor table is discovered again every draw; changed resource
values enter that draw's generated SPIR-V. There is no shader cache retaining
old catalogue values. Missing runtime descriptor matches raise ImageDescriptor.
Anisotropy, unsupported formats, tiling, arrays, semantic sampler flags,
stores/atomics, LDS and other excluded features retain named errors/refusals.

Texels use **the same GraphicsAbi::mem_word, MAP walk and exact byte coverage**
as buffers. The existing conservative readable-MAP mirror includes all mapped
texture bytes, even when descriptors were loaded through guest pointers.
It still has a 256-MiB limit including tables, coverage, launch and indices;
no additional texture upload or budget is introduced. Unmapped/protected
texels fault on actual access. A border/zero-weight tap is not required to
read unmapped memory. Incremental GPU upload still compares exact page bytes;
permissions and guest scalar/table data are reread each draw. This does not
claim to eliminate the full CPU read of readable MAPs.

Resident-target feedback works for texels too: aliases are checked by the
same word-read hook. A hit discards the provisional image, publishes the
committed target and retries once. Discovery also notices scalar descriptor
reads overlapping a dirty target before interpreting those bytes. Label,
wait, barrier, completion/error and flip dependencies keep the publication
rules recorded in `t5-rects.md`; no target is committed after a shader fault.
The new log counter `textured_executed` counts successful image draws only.

## Quads, helpers and EXEC

**READ:** Vulkan specifies fragment quad members as adjacent 2×2 framebuffer
locations in GCN X/Y order, including helper invocations where necessary:
[Khronos shader quad/helper rules](https://docs.vulkan.org/spec/latest/chapters/shaders.html).
GraphicsAbi uses native subgroup quad broadcasts in the fragment stage and
its local invocation index for isolated predicate bits. Vk checks fragment
BASIC/QUAD support; absence is `skipped_images_fragment_quads_unavailable`.
There is no requirement or claim of a wave64 Metal subgroup.

The runtime admits masks made from EXEC/VCC predicates and saved masks,
including WQM, save/restore, narrowing and cmpx. A separate conservative
mask gate rejects user/literal lane-selection masks and mask observations
that would require a real wave64. Both halves of a mask must retain their
provenance. The recompiler independently retains its narrowing/parking,
scalar-divergence, whole-wave SCC/VCC and derivative-in-divergent-flow checks.
No inactive lane or whole-wave reduction is approximated.

An EXP writes an explicit per-invocation exported flag. A fragment that
never exports under guest EXEC is killed at the wrapper exit, preserving
the destination. This keeps native coverage/helper suppression independent
of the guest's execution mask. Helper atomics have no external writes and
undefined return values by the Vulkan contract; `wave_faulted` selects false
for helpers rather than branching on such an undefined returned status.

**MEASURED (actual capture compilation):** the real shaders exposed two
old-destination proof gaps. The compiler now tracks active invocation and
saved active-mask facts separately from the EXEC epoch used for VGPR
uniformity. Full-EXEC WQM, identity moves and restoration of a saved active
mask retain the activity proof. Writes in the active arm of an unchanged
EXEC test also need no old destination: parked invocations never execute
that SPIR-V arm. Facts intersect at joins, clear on writes to either half,
and participate in loop convergence. No epoch is reset and no undefined
source is supplied. An authored positive/negative regression admits a first
VGPR write in the active arm and a full-mask restore, while still refusing
a read of that VGPR after the merge in lanes that never initialized it.
The old EXEC guard test now uses a narrowing mask of 1 rather than all-one
EXEC, and checks that the all-one identity case is valid.

**READ (8e numerical boundary):** this integration uses the exact existing
software texture implementation, including its supervisor-approved filtering
precision model. Its eight-bit weights/log LOD, footprint and accumulation
choices labelled ASSUMED in `port-8e-images.md` remain assumptions, not new
PS4 measurements or a measured hardware error bound. There is no native
sampler substitution or new filtering approximation in DrawEngine.

## Captures and evidence

**MEASURED (stopped S24 log, previous backend):**
`/private/tmp/t5-rects-fixes-s24/runs/resident-release` finished with 1,356
submits, 1,454 executed draws, zero submit errors, 3,292 `skipped_images_8e`
and one `skipped_graphics_exec_slice`. Both AUTO and OFFSET_2 dependency
files now exist. The supervisor reports the dark-grey background rectangle;
no textured output from this new worker build has been measured on Metal.

**MEASURED (worker, no GPU):** the existing
`opgpu-ibs/draw-strip-offset2.opgpdump` already contains both textured shader
classes. Actual descriptor admission, production instruction/EXEC gating,
VS/fetch compilation, and PS native/register-array `spirv-val --target-env
vulkan1.1` all pass. Observed descriptor metadata (no bytes/images in git):

| PS dwords | Image | Width × height | Pitch | Tile slot | Level bytes |
|---|---|---:|---:|---:|---:|
| 67 | R8_UNORM | 10 × 10 | 128 | 8, linear | 1,280 |
| 67 | R8_UNORM | 50 × 4 | 64 | 8, linear | 256 |
| 341 | RGBA8_UNORM | 43 × 36 | 48 | 8, linear | 6,912 |

All observed views have last level zero. Observed sampler filters are
XY linear, Z linear (irrelevant for these 2D views), mip point; X/Y clamp
to the last texel, LOD range 0..4095 in 4.8 units. Admission establishes
supported modes, not rendered pixels or proven GFX7 filtering precision.

`--capture-draw-class textures` and the matching S24 flag retain rectangle
selection and additionally save the first strip submit containing each
67/341-dword MIMG PS. Files are `draw-strip-auto.opgpdump`,
`draw-strip-offset2.opgpdump`, `draw-textured-67.opgpdump` and
`draw-textured-341.opgpdump`. Shader length selects a capture only; execution
never uses it to replace or classify shader behavior. Captures preserve the
pre-submit register/packet state and complete bounded MAP/backing snapshot,
including all code, fetch subroutines, descriptor tables, buffers, texels,
targets, aliases and labels. Existing snapshot bounds are unchanged (256 MiB
of MAP extents plus bounded metadata, at most 65,536 MAPs), with at most four
successful files and 128 snapshot attempts. Default capture and the existing
`rectangles` selector retain their behavior.

## Validation and remaining Metal gate

**MEASURED:** all 80 default runtime CPU tests pass (29 ignored). The
focused 8e library/image/error/page-walk suite passes 26 CPU tests (five
GPU tests ignored); both Vulkan ownership tests and all 16 S24 Python tests
pass. Clippy with warnings denied, formatting and offline release builds
also pass. Authored CPU tests cover descriptor-table mutation, named sampler
refusal, revoked descriptor permissions, mask-half overwrite, conditional
initialization and capture/replay of both textured classes. GPU tests are
explicitly ignored here because this sandbox has no Metal access.

New ignored GPU coverage checks coloured guest texels with nearest and
bilinear filtering, real quad get_lod, 21 samples, narrowed EXEC output
suppression, active-arm initialization/restore, protected texel faults and
resident colour-target sampling/publication/retry. Captured replay compares
against a control that NOPs only image draw packets in private replay memory;
all state, buffer draws and label packets remain. It requires executed image
draws, nonuniform changed pixels attributable to those draws, no textured
draw lost to a refusal,
and identical ordered label/completion events. Only counts and FNV-1a-64 are
printed; no firmware golden hash or image is manufactured or stored in git.

The following CPU command has passed on the existing capture:

```sh
OPGPU_TEXTURE_FRAME=/private/tmp/t5-rects-fixes-s24/runs/resident-release/opgpu-ibs/draw-strip-offset2.opgpdump \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_texture_descriptors_and_shaders_validate_without_gpu -- --ignored --exact --nocapture
```

Run the full ignored draw suite on Metal. This includes both originally
failing interpolation tests and the private textured pixel replay, using
already available files:

```sh
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump \
OPGPU_RECT_FRAME=/private/tmp/t5-rects-fixes-s24/runs/resident-release/opgpu-ibs/draw-strip-auto.opgpdump \
OPGPU_TEXTURE_FRAME=/private/tmp/t5-rects-fixes-s24/runs/resident-release/opgpu-ibs/draw-strip-offset2.opgpdump \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --test-threads=1 --nocapture
```

Exact release S24 command (keeps the prior completion-budget modules):

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-textures-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-textures-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label textures-release --wait 180 \
  --module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/orbis.ko \
  --opgpu-module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/opgpu.ko \
  --opgpu-draws --opgpu-frames /private/tmp/t5-textures-s24/frames \
  --opgpu-capture-draw-class textures
```

For either new textured file, set `OPGPU_TEXTURE_FRAME` to its path under
`/private/tmp/t5-textures-s24/runs/textures-release/opgpu-ibs/` and run both
private texture tests:

```sh
OPGPU_TEXTURE_FRAME=/private/tmp/t5-textures-s24/runs/textures-release/opgpu-ibs/draw-textured-341.opgpdump \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_texture_ -- --ignored --test-threads=1 --nocapture
```

CPU/build reproduction:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn-spirv/Cargo.toml --lib --test images --test errors --test page_walk
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/vulkan/Cargo.toml
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/runtime/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/gcn-spirv/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/vulkan/Cargo.toml --all-targets -- -D warnings
python3 -m unittest discover -s tests/orbis -p test_syscore_explore.py
```

## Proposed chapter 09 amendment (not applied)

> DrawEngine binds port 8e through per-site descriptor-value catalogues rebuilt
> from supported guest scalar loads/construction at each draw. MIMG validates
> actual SGPR T#/S# values and reads texels through the existing bounded MAP
> mirror, permissions, resident-feedback and fault path. Fragment quads use
> Vulkan's raster quad order/helpers, with a checked BASIC/QUAD capability;
> no wave64 reduction is assumed. The compiler tracks active-invocation and
> saved-mask facts separately from uniform-value epochs. Guest EXEC controls
> export, and absent exports preserve the destination. Unsupported discovery,
> descriptors, masks and image modes retain named refusals. Filtering retains
> the explicit port-8e precision assumptions. Selectable private captures cover
> 67/341-dword textured classes; actual nonuniform textured pixels and the
> label/fault regressions remain Metal validation gates for T5.

## Git handoff

Both requested staging/commit steps were attempted in order. Each staging
attempt failed before a commit could be made:

```text
fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-rects/index.lock': Operation not permitted
```

All 20 changed/new files remain unstaged on `t5/rects`. No push or merge ran.
Suggested two commits: `Fix opaque alpha in P1/P2 interpolation fixtures`
(the fixture/diagnostic change and `t5-rects.md` note), then
`Bind compositor textures through the guest-VA image ABI` (integration,
compiler activity proofs, capture/test support and this note). No protected
architecture, ADR, build/source path or private capture/image was added.

## Supervisor runs (2026-10-26, Metal, release)

**MEASURED:** all 27 ignored GPU draws tests pass with the private captures (draw-frame, AUTO strip,
OFFSET_2 strip), including `private_texture_headless_replay_changes_nonuniform_textured_pixels`.
S24 `/private/tmp/t5-textures-s24/runs/textures-release` (180 s): 1,622 submits, 1,296 draws executed,
4 of them textured; refusals `skipped_target_count` 20; **errors 1**: submit 502 `BadPacket`
(`malformed PM4: Truncated … need: 3, have: 2`), the same live-only parse class as the earlier
rectangles run. Frame 18 shows a bordered panel at the bottom centre (x 610–1310, y 986–1080, partly
off-screen) at very low intensity (channel values 1–9 of 255); the last frames are black again.
Whether the low intensity is a fade-in animation or a conversion defect is open.

## Live PM4 investigation after the texture run

**MEASURED:** the only failing submit is 502, root IB 5, VA
`0x1000100900`, 1,314 dwords (5,256 bytes), fault byte offset 5,244,
consumed FNV-1a-64 `9bc277f788c1ad22`. This extent fits inside one
16-KiB page. The ordinary manifest records its descriptor but has
`captured=0,file=null`: its 512-KiB payload budget was exhausted.
The dependency dumps are from submits 338 and 501, **not 502**. Reading
the same VA/length from those snapshots gives respectively
`f6dcd204c2f336eb` and `708f302229ac37dc`. Those different points in time
cannot establish that submit 502's bytes changed during its execution.

**READ:** the executor owns each fetched IB's bytes; its walker cannot
observe guest writes midway through walking that owned copy. It follows
nested descriptors with their own exact sizes and resumes a parent in
dwords. MAP mutation and SET_MEM_TABLE replacement are excluded for the
whole borrowed service call. Root IB fetches remain ordered after preceding
GPU writes/publication; prefetching all roots as an attempted race fix would
change GPU-generated command semantics. No retry, truncation padding or
speculative parser repair is justified by the available evidence.

**IMPLEMENTED, diagnosis still open:** capture now retains at most 16 MiB
of admission IBs for the current submit independently of the ordinary file
budget. On a fault it writes the **actual consumed** IB, its admission copy
when available, and an immediate read at the fault boundary. The manifest
records root index, nesting depth, exact descriptor size, fault offset,
three fingerprints and the translated backing fragments. At most eight
faults, three copies of at most 4 MiB each (96 MiB), mode 0600, under the
selected private capture directory. The fault read is evidence only and
never feeds execution. A synthetic regression checks a packet body crossing
a 16-KiB/noncontiguous MAP boundary, exact truncation, and ERROR without
completion. Capture tests check changed copies, exhausted ordinary budgets,
file permissions and the eight-fault bound. A future live fault can now be
compared at the correct submit, rather than against a different frame.

## Colour-target refusal evidence

**MEASURED:** the live `skipped_target_count` diagnostic has `targets=[]`,
`CB_COLOR_CONTROL=0xcc0010`, `CB_TARGET_MASK=0xf`,
`CB_SHADER_MASK=0xf`, and no DB target. It does **not** show multiple
colour targets. The old reason combined zero and multiple attachments;
its aggregate count of 20 cannot establish how many were in either group.
The saved textured submit's seven draws all have one colour target.

**READ:** drawstate excludes slots whose `CB_COLORn_INFO.FORMAT` is
COLOR_INVALID, even when their target-mask nibble is nonzero, matching
radeonsi's empty-slot state. MRT cannot be inferred from nonzero mask bits.
The runtime/graphics ABI currently supports one MRT0 export/attachment;
independent MRT exports, per-attachment formats and blend state are not
implemented and must not be rendered into MRT0 as a substitute.

**IMPLEMENTED:** separate `skipped_no_colour_target` and
`skipped_multiple_colour_targets` counters/refusals. A CPU regression checks
explicitly unbound COLOR_INVALID with masks still enabled and a genuinely
bound two-target state. Neither is claimed as an executed colour draw.

## Low-intensity panel: CPU and displayed-frame evidence

**MEASURED:** the new CPU probe executes the captured VS, fetch subroutine
and PS with the interpreter, real MAP-backed constants and texels, programmed
parameter coefficients/flat state, perspective or linear barycentrics, native
quad coordinates, FP16 exports, and the stated blend over the destination.
The first textured dependency capture is submit 501. Sampling the visible
geometry and thin edge bands gives:

| Draw | PS dwords | Vertex PARAM0 alpha | Export alpha after FP16 | RGB over black, 0–255 |
|---|---:|---:|---:|---:|
| White panel fill | 57 | 0.0034365305 | 0.003435135 | 0.8759594 |
| White textured border | 67 | 0.06873061 | 0–0.034484863 | 0–8.793640 |

Border source RGB stays exactly `(1,1,1)`. Its R8_UNORM coverage texture,
linear tiling slot 8, samples alpha 0–0.5019608 with zero RGB selectors.
The shader combines that coverage with the small vertex alpha. The colour
target is format 10 (8:8:8:8), number type 0 (UNORM), component swap 1;
PS exports are FP16. Neither this texture nor the destination is sRGB.
`CB_BLEND0_CONTROL=0x65010504` computes RGB as
`src.rgb * src.a + dst.rgb * (1-src.a)`, and alpha as
`src.a + dst.a * (1-src.a)`. There is no extra 1/255 scale in the path.

**MEASURED:** CPU-only sequential composition of all seven captured draws,
with UNORM quantization after each draw, matches **791 sampled displayed
pixels exactly**, including **471 predicted nonblack pixels**; maximum
channel error is **zero** against private `frame-000018.ppm`. This checks
the existing Metal output without requiring Metal in this sandbox.
Frame 18 has 65,989 nonblack pixels, seven distinct RGB triples (including
black), maximum channel 9, RGB payload SHA-256
`18934b1241173a336562c38b119ffbef1b2c3fbf4d9704de05335e186ec7d428`.
The panel footprint agrees with the captured geometry; the one extra pixel
at (0,0) comes from the captured 1x1 draw. The other two 67-dword draws are
above/below the screen, and the 341-dword draw is entirely below/left of it.

**INFERENCE:** low intensity at this captured instant is the actual small
alpha supplied by the compositor (consistent with fade-in), not a texture,
FP16 export, destination conversion or blend defect. No brightness or
conversion change is appropriate. The capture does not establish the later
animation timeline or the cause of later black frames.

**IMPLEMENTED:** authored nearest/bilinear CPU fixtures check the probe
against four known opaque colour quadrants. Private CPU statistics and
sequential displayed-frame comparisons store no input bytes or images in
git. A new ignored GPU test isolates each visible image draw over black and
checks its pixels against CPU source alpha/colour/blend, retaining every
state/label packet and comparing event streams. Its 1/255 bound is the
existing port-8e sampling comparison bound; the old tests' tolerances are
unchanged. The newly isolated GPU comparison still needs the supervisor's
Metal run.

## Follow-up validation and exact supervisor commands

**MEASURED (worker, no Metal):** all 83 default runtime CPU tests pass;
32 tests remain ignored (30 in the draw integration binary). Runtime
`cargo clippy --all-targets -- -D warnings`, formatting, and the release
`opgpu` build pass. The private descriptor/native+spill compilation audit,
colour statistics, and displayed-frame comparison all pass in release.
The new GPU comparison is compiled but not executed here.

CPU-only displayed-frame proof:

```sh
OPGPU_TEXTURE_FRAME=/private/tmp/t5-textures-s24/runs/textures-release/opgpu-ibs/draw-textured-341.opgpdump \
OPGPU_TEXTURE_PPM=/private/tmp/t5-textures-s24/frames/frame-000018.ppm \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_texture_displayed_frame_matches_cpu_probe -- --ignored --exact --nocapture
```

All ignored draw tests, including the new isolated image/alpha/blend oracle:

```sh
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump \
OPGPU_RECT_FRAME=/private/tmp/t5-rects-fixes-s24/runs/resident-release/opgpu-ibs/draw-strip-auto.opgpdump \
OPGPU_TEXTURE_FRAME=/private/tmp/t5-textures-s24/runs/textures-release/opgpu-ibs/draw-textured-341.opgpdump \
OPGPU_TEXTURE_PPM=/private/tmp/t5-textures-s24/frames/frame-000018.ppm \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --test-threads=1 --nocapture
```

Fresh release S24 run with the same completion-budget kernel modules and
bounded fault evidence enabled by the existing capture flag:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-texture-audit-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-texture-audit-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label texture-audit-release --wait 180 \
  --module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/orbis.ko \
  --opgpu-module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/opgpu.ko \
  --opgpu-draws --opgpu-frames /private/tmp/t5-texture-audit-s24/frames \
  --opgpu-capture-draw-class textures
```

Inspect `opgpu-backend.log` and `opgpu-ibs/ib-faults.jsonl` under
`/private/tmp/t5-texture-audit-s24/runs/texture-audit-release`. Any captured
fault has matching `fault-NN-{admission,consumed,reread}.bin` files
(admission is absent for an IB not present in the bounded root snapshot;
reread is absent on a memory fault). These are private evidence for the
still-unresolved submit corruption, not a claim of a parser fix.

## Proposed chapter 09 follow-up amendment (not applied)

> Malformed-command diagnostics preserve the actual consumed IB and its exact
> descriptor size/nesting, independently of bounded startup observations.
> Optional private fault capture compares admission, consumed and fault-time
> reads through the same MAP translation. Evidence reads never replace or
> retry command execution. Unbound colour outputs and multiple bound colour
> outputs have distinct named refusals; unsupported MRT is never collapsed
> into MRT0. Captured colour validation can execute VS/fetch/PS on the CPU,
> sample real descriptors and constants, apply per-draw UNORM blending, and
> compare sampled displayed pixels without storing captured bytes or images
> in the repository.

## Follow-up Git handoff

Staging was attempted after each of the three steps. Git cannot create the
shared worktree index lock in this sandbox (`Operation not permitted` at
`openprospero/.git/worktrees/openprospero-rects/index.lock`), so no worker
commit was made. No push, merge, bd command, architecture/ADR edit, protected
build/source path, private bytecode or image was added.

## Submit 499: command storage lifetime fix

**Supervisor MEASURED:** all 30 previously ignored draw tests passed on
Metal. The 300-second audit run completed 2,719 submits, 2,399 executed
draws (12 textured), with 20 `skipped_no_colour_target`, one
`skipped_graphics_exec_slice` and one error. ShellUI's system-error dialog
rendered its text through the image path. The separate investigation of
that dialog's cause is outside this change.

### What the three copies establish

**MEASURED (private artifacts, CPU):** root IB 5 of submit 499 starts at
`0x1000100900`, has 1,314 dwords / 5,256 bytes, and traverses two backing
segments in **VA order**: `(0x177500900,1792)`, then
`(0x1774ff000,3464)`. Physical offsets decrease at the split; sorting these
segments by physical address would be wrong. The existing reader already
copies them in VA order into consecutive destination slices.

The admission copy parses all 291 packets to its exact end. Its final EOP
starts at byte 5,232. Admission to consumed changes 1,700 bytes: five in the
first segment and 1,695 in the second. The cross-fragment packet at
1,784–1,800 is unchanged. Later packet boundaries change with the contents
of the command stream; consumed ends in a real truncated register packet
at 5,244. This is changed command storage, not a fragment concatenation or
walker resume error. In the preceding dependency snapshot these physical
segments have only their command-buffer VA mappings; they do not alias a
colour target.

Consumed to reread changes **only four bytes, 32–35**. The consumed IB's
EOP at byte 40 has timestamp DATA_SEL and writes eight bytes to IB+32.
Thus the second hash change is explained by the runtime's own timestamp
store while executing the owned copy; it is **not evidence of a second
CPU rewrite**. The three FNV-1a-64 values remain:

| Phase | FNV-1a-64 |
|---|---|
| Admission | `59f68297ac137f10` |
| Consumed | `5fd1d7ba8e8b1442` |
| Reread | `20b9906952d36430` |

**READ:** there is no early SUBMIT_COMPLETE in this path: the executor emits
it only after all roots and final writeback, and the guest transport waits
for completion/error, not just command consumption. The lifetime hole was
**lazy root-IB acquisition after earlier producer-visible memory labels**.
A guest CPU polling those labels can recycle command-ring storage while a
later submitted root has not yet been read. Synchronous submit return does
not protect storage from another polling producer thread. Each already
fetched IB was immutable, but the remaining submitted roots were not owned.

**FIX:** acquire all explicitly submitted root command streams before the
first EOP/WRITE_DATA or other execution effect. Bytes are bounded by the
existing dword execution budget (16 MiB by default, at most 128 descriptors).
Read/budget failures for later roots are retained and raised at their
execution position, so completed prefix labels survive exactly as before.
Nested IBs still fetch through MAPs at their ordered jump; all call/chain,
depth, permission and execution-budget checks remain.

A naive immutable snapshot would lose GPU-generated commands. Instead a
submit-local Backing wrapper forwards all runtime writes and patches the
still-pending command copies by **backing ID and physical byte overlap**.
This includes EOP/WRITE_DATA, aliases, fragment boundaries and resident
render-target writeback. Pending copies remain enrolled until preceding
resident work is published. The currently executing frame remains its own
immutable copy, as before. Resource/shader/vertex/texture memory retains its
ordinary ordered reads and existing CPU-write coherence rule; this change
owns command streams, not a second snapshot of all guest memory. No label
is suppressed, fabricated, reordered or delayed to submit completion.

### Regressions and the remaining EXEC refusal

**MEASURED:** the authored recycling test uses the same 1,314-dword extent,
1,792/3,464 split and decreasing backing offsets. A CPU producer rewrites
the later IB on the first visible release label. Execution consumes the
admitted stream and reaches its final EOP. Separate tests prove that
ordered GPU writes through physical aliases update later command bytes,
and that later acquisition/budget faults preserve earlier labels without
SUBMIT_COMPLETE.

The ignored CPU test also uses the **actual private admission and consumed
copies** and their recorded backing segments. Replacing the live storage
with consumed bytes on an early release still completes the admission
stream: nine skipped no-draw packets and three labels. As a negative
control, admitting consumed bytes directly reproduces **the same consumed
hash and BadPacket at byte 5,244**. No padding, malformed-command retry or
success substitution was introduced. The test checks that the consumed to
reread delta lies entirely in executed timestamp destinations.

**IMPLEMENTED, Metal pending:** an authored GPU regression puts a later
root IB in a read-only alias of a render-target pixel. The admitted word is
invalid. A preceding draw produces a Type-2 NOP there; resident writeback
must update the pending copy, or the submit fails. Its CPU negative control
confirms that omitting the GPU write really faults.

**MEASURED / READ:** the remaining refusal is the 160-dword PS at
`0x1087fbbe00`: `s_mov_b64` reads EXEC at dword 21 and restores it at dword
156. It stays outside the buffer-only lane-invariant EXEC contract. The
counter now names **`skipped_graphics_exec_read`**. Bounded diagnostic detail
includes shader stage, code VA, instruction offset and opcode. Other cases
have separate `exec_write`, `exec_read_write`, `exec_cmpx`, `exec_saveexec`
and `exec_wqm` names. Authored LLVM instruction tests cover all six reasons;
the image predicate/mask admission rules are unchanged.

### Validation and supervisor commands

CPU suite, lint and release build:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/runtime/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
OPGPU_IB_FAULT_DIR=/private/tmp/t5-texture-audit-s24/runs/texture-audit-release/opgpu-ibs \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test execution private_fault_copies -- --ignored --nocapture
```

All ignored draw tests (now **31**, including resident writeback into a
pending command root), with the already validated capture/PPM pair:

```sh
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump \
OPGPU_RECT_FRAME=/private/tmp/t5-rects-fixes-s24/runs/resident-release/opgpu-ibs/draw-strip-auto.opgpdump \
OPGPU_TEXTURE_FRAME=/private/tmp/t5-textures-s24/runs/textures-release/opgpu-ibs/draw-textured-341.opgpdump \
OPGPU_TEXTURE_PPM=/private/tmp/t5-textures-s24/frames/frame-000018.ppm \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --test-threads=1 --nocapture
```

Release S24 retirement regression, reusing the completion-budget modules:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-ib-retirement-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-ib-retirement-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label ib-retirement-release --wait 300 \
  --module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/orbis.ko \
  --opgpu-module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/opgpu.ko \
  --opgpu-draws --opgpu-frames /private/tmp/t5-ib-retirement-s24/frames \
  --opgpu-capture-draw-class textures
```

### Proposed chapter 09 amendment (not applied)

> SUBMIT acquires its explicit root command streams before any execution
> effect can release command storage to a polling producer. Acquisition is
> bounded by the execution dword budget; later faults retire at their ordered
> position. A submit-local backing wrapper applies exact GPU writes, including
> aliases and render-target publication, to pending command copies. Nested
> commands retain ordered MAP fetches; shader/resource memory retains the
> ordinary coherence path. This separates command-storage ownership from
> submit completion without moving or synthesizing EOP/label events.

**Worker validation MEASURED:** 88 default CPU tests pass. Runtime clippy
(all targets, warnings denied), formatting and release build pass. The
private fault-copy regression passes in release and reproduces the exact
old consumed hash/offset in its negative control. The earlier 791-pixel
displayed-frame CPU comparison still has zero error. The new resident
writeback GPU regression is compiled and ignored here because Metal is
unavailable; the supervisor's final Metal run must validate all 31 draw
tests and the live run must verify zero BadPacket errors.

**Git:** staging this fix was attempted, but the sandbox still cannot create
`openprospero/.git/worktrees/openprospero-rects/index.lock` (`Operation not
permitted`). No commit, push or merge was made. Changes are confined to
runtime code/tests and this research note; all captured bytes remain under
`/private/tmp`.

## Final review fixes

2026-10-27, `t5/rects`. Three merge-blocking independent-review findings
are corrected. All new shader streams, memory and colours are authored
fixtures; no private bytes or images are added.

**P1, cached mirror tail (IMPLEMENTED):** the upload comparison snapshot now
ends before the launch/status tail. Launch SGPR writes and GPU fault/status
writes therefore never leave supposedly authoritative comparison bytes.
Every subsequent upload covers that suffix, including indices. If the MAP
set shrinks and then grows, a remapped guest page occupying the former tail
is beyond the valid comparison prefix and must be uploaded. The reusable
Vulkan allocation and incremental comparison of immutable mirror pages
remain; the cost is uploading the 16-KiB tail and index stream each draw.
No shader store can mutate the retained read-only prefix.

The ignored `final_review_cached_heap_remap_clears_former_launch_tail`
regression draws with N mirrored pages, UNMAPs the highest page, draws with
N-1, then remaps a fresh zero backing and draws again. The middle launch
writes `0x11223344` at the exact offset later read from the remapped page.
Its shader exports red for a nonzero word and opaque black for zero. The
test requires black, all three draws and their labels/completions, no
refusals, and incremental-upload counts proving cached heap reuse. The CPU
compilation check validates native/spill modules and the poison SGPR launch.
The GPU result remains unmeasured in this sandbox.

**P2, scalar destination width (IMPLEMENTED / CPU MEASURED):** descriptor
discovery invalidates destinations using the decoder's operand-width rules,
including both words of unmodelled `s_bfe_u64`, `s_bfe_i64` and
`s_ashr_i64`. Scalar moves preserve only explicitly modelled results;
vector instructions with scalar destinations also invalidate their decoded
destination span. The CPU regression follows each wide operation with
`s_mov_b32` of the low word and checks unresolved resource refusal, unchanged
target and preserved EOP/completion, rather than a fault from a stale high
address word. A separate arm checks that `s_bcnt1_i32_b64` invalidates only
its 32-bit destination and preserves the adjacent known pointer word.

**P2, BLEND_BYPASS (IMPLEMENTED / CPU MEASURED):**
`ColorTarget::blend_enabled()` now includes `CB_COLOR0_INFO.BLEND_BYPASS`.
This effective state feeds Vulkan's attachment blend enable, blend-control
admission, constant requirements and CPU blend oracles. CPU checks cover
all ENABLE/BYPASS combinations and admission of otherwise unsupported blend
controls while bypassed. The ignored
`final_review_blend_bypass_writes_source_rgba_over_opaque_black` test uses
blend `0x65010504`, source RGBA `(1,0,0,0.5)` and opaque black. With bypass
it expects RGBA approximately `(255,0,0,128)`; its normal-blending control
expects `(128,0,0,255)`. Both require successful drawing and original labels.

**Worker validation (MEASURED, no Metal):** 91 default runtime CPU tests
pass; 36 tests are ignored, including 33 in the draw integration binary.
The 45 default drawstate tests pass (two capture tests ignored). Runtime
and drawstate all-target clippy with warnings denied, formatting and the
release `opgpu` build pass. GPU regressions are compiled and explicitly
ignored; no GPU or console result is claimed.

Run just the two new GPU regressions in the supervisor's Metal session;
they require no private capture or image:

```sh
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws final_review_ -- --ignored --test-threads=1 --nocapture
```

**Git:** `git add -- docs/research/t5-textures.md graphics/drawstate/src/state.rs
graphics/runtime/src/draw.rs graphics/runtime/src/textures.rs
graphics/runtime/tests/draws.rs` failed with `Operation not permitted` while
creating
`/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-rects/index.lock`.
No commit, push or merge ran. Suggested branch commit message:
`Fix cached mirror tail, scalar descriptor widths and blend bypass`.
