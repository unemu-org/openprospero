# T5 buffer-only rectangles — op-xe1.8

2026-10-26, branch `t5/rects`, base `b86dffc`. Worker implementation and
validation handoff. `CLAUDE.md`, architecture README, chapter 09 including
its 2026-10-26 amendments, and `t5-draws.md` were read. No architecture,
ADR, beads, pins, build patches, freebsd-src or console changes/runs.
All ISA, vertices and colours added to tests are authored fixtures assembled
with LLVM gfx701. Private captures, shader bytes and pixels stay outside git.

The [Metal follow-up](#metal-follow-up-resident-targets-and-export-correction) below supersedes
the initial validation boundary, commands and Git handoff.

## Initial evidence boundary

**READ:** the previously measured compositor catalogue identifies a
37-dword VS, 12-dword fetch subroutine and 57-dword vertex-colour PS;
the procedural PS has 160 dwords and a VCC branch. Both are buffer-only.
The other rectangle PS classes use MIMG and remain port-8e refusals.
The older saved logs report perspective-centre plus position X/Y inputs
(`SPI_PS_INPUT_ENA/ADDR = 770`), one/two PS parameters, offsets 0/1,
full POS0/PARAM0/PARAM1 exports, blend `0x65010504`, and depth `0x700794`.
These are shader metadata/register observations, not instruction bytes.

**MEASURED (this worker):** only the original startup-clear dependency dump
exists in the supplied directories. There is no saved rectangle code/data
snapshot on which to run an honest rectangle compilation or pixel replay.
The supervisor confirmed this and requested selectable captures. New
capture selection, synthetic CPU checks and ignored GPU/private regressions
are implemented. Actual 57/160-dword compilation, procedural VCC uniformity,
GPU pixels and captured nonuniformity remain pending the supervisor run.
No GPU or S24 success is claimed by this note.

## Execution contract

**READ (implementation):** AUTO with initiator 2 and OFFSET_2 with initiator
0 admit one-instance filled triangle lists (4) and strips (6), at most
65,536 indices/vertices. Predication, other packet classes, restart and
index swap/reserved modes remain named refusals. OFFSET_2 adds its offset
in **elements** to INDEX_BASE; it checks offset + count against max_size,
reads 16/32-bit indices through MAPs, and applies VGT_INDX_OFFSET with
32-bit wrap. Strips expand to triangle lists preserving alternating
winding and the requested first/last provoking vertex. Degenerates retain
ordinary Vulkan zero-area behaviour.

Fetch targets must be available in the call's user-SGPR pair. Main and
subroutine code are re-read through MAPs. The existing `compile_full`
inlines the actual `s_swappc_b64` subroutine and checks `s_setpc_b64`'s
return address. Unknown/computed targets, nested calls, loops, EXEC changes,
ADD_TID, wave/lane operations, stores and atomics retain named refusals or
actual shader faults as appropriate. Forward SCC/VCC branches go through
the existing recompiler's uniformity proof. A divergent VCC reduction is
still an error; no per-fragment replacement of a whole-wave branch exists.

Two small compiler corrections support this:

- The unconditional NoSubroutine fault/return arm no longer participates
  in continuing register facts. Successful callees can initialize new
  VGPRs without making their pre-call undefined values into launch inputs.
- Under proven full entry EXEC and no VSKIP, VINTRP P1/MOV do not read their
  overwritten destination. P2 still requires its accumulated destination;
  partial EXEC retains preservation checks. No undefined input is zeroed.

**READ (parameter ABI):** up to two full float4 parameters are supported.
The VS wrapper runs the translated, read-only VS for the three corners of
each expanded triangle, on the GPU. Every invocation therefore obtains the
same parameter triple. It sends those triples as flat varyings and emits
basis coordinates `(0,0)`, `(1,0)`, `(0,1)` as perspective and linear
varyings. It selects the corresponding corner's real POS0 for rasterisation.
The repeated VS has no guest writes or cross-lane observations; there is
no CPU execution fallback, fixed-function vertex fetch, substituted shader,
geometry shader, or required barycentric/subgroup extension.

The push block remains 96 bytes. Offset 40 now carries the owned expanded
vertex-ID stream address; root/fault and user-SGPR pointers remain at
0/8/16/24, and runtime-zero at 32. V# fields are still decoded in the
shader, without origin tracking or descriptor fields in push constants.

SPI_PS_INPUT_CNTL.OFFSET selects the VS parameter; FLAT_SHADE uses the
chosen provoking value with zero deltas. Smooth parameters use P0 and
P10=P1-P0/P20=P2-P0. VINTRP P1 computes `P10*S + P0`; P2 computes
`P20*S + D`; MOV selects the actual coefficient. Arithmetic uses the
existing GCN float/NaN lowering, including its documented interpreter
model boundary for VINTRP product rounding. A P1 intermediate is not
replaced with the final interpolated value. The synthetic GPU oracle
exports P1 and P2 separately and includes nonunit clip W.

The launch decoder retains ENA versus ADDR allocation: disabled reserved
inputs remain undefined. Centre/centroid and perspective/linear groups
are selected from the decoded launch. With one centred sample, the
centroid of a covered pixel is its centre; multisampling and shifted sample
locations remain refused. Position X/Y use FragCoord. Pull-model/sample
inputs, default parameters, cylindrical wrap, point sprites, parameter
packing, perspective-disable, and unsupported barycentric controls are
named errors. Conditional or incomplete VS parameter export sequences
are refused. M0 uses this ABI's single primitive/allocation slot (zero);
another allocation request is an interpolation fault.

**READ (fixed function):** blend `0x65010504` selects additive RGB
`src.rgb * src.a + dst.rgb * (1-src.a)` and separate alpha
`src.a + dst.a * (1-src.a)`. Vulkan's attachment uses exactly those factors;
other enabled blend words remain refused. FP16 MRT0 is unpacked by the
existing graphics ABI. Existing target/channel masks and LOAD are retained.
Depth `0x700794` is admitted only with explicitly known invalid Z/stencil
formats and no DB target. It has Z_ENABLE=0 and Z_WRITE_ENABLE=1: no DB
attachment is created or written. Enabling tests or binding a DB target
retains a refusal. Existing host raster/UNORM deviations accepted by the
supervisor in `t5-draws.md` are unchanged.

**READ (ordering):** successful GPU work is retiled through writable MAPs
before returning to the IB walker and later EOPs. A refusal leaves the
target unchanged and continues labels/completion. A real MAP, shader or
GPU fault withholds publication and later events. Unconfirmed fences
still quarantine resources and `_exit(70)` in the Vulkan leaf.

## Mirror-budget diagnosis and bound

**MEASURED (read-only analysis of supervisor artifacts):**
`/private/tmp/t5-sup-submit-completion/runs/submit-deadline/opgpu-backend.log`
SHA-256 `cc5c201a41074fe74a96e7887a5f377186ea8850d40ab895bad46ea4da1167d7`
contains four distinct MAP layouts at the budget refusal. Statistics were
recomputed from each logged `(va,size,attr)` tuple, coalescing adjacent
fragments by 16-KiB guest page. Every resulting page is fully readable;
none needs a coverage bitmap.

| Log line | MAPs | Readable bytes | Pages | L2 tables | Mirror bytes including metadata/tail |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 216 | 47,577 | 195,067,904 | 11,906 | 8 | 195,739,648 |
| 282 | 46,553 | 190,873,600 | 11,650 | 8 | 191,545,344 |
| 283 | 45,529 | 186,679,296 | 11,394 | 8 | 187,351,040 |
| 284 | 45,017 | 184,582,144 | 11,266 | 7 | 185,188,352 |

The largest layout has 148,897,792 readable bytes in VA high word 16,
35,667,968 in high word 15, 10,485,760 in high word 17 and 16,384 in
high word 8. The context-wide copy exceeds 128 MiB with **data alone**;
fragment rounding or coverage-mask overhead does not cause these refusals.
The historical total of 1,738 refusals is the supervisor's measurement,
not a count of 1,738 independent snapshots or a new worker S24 run.

**READ (chosen correction):** raise the global, bounded mirror limit to
256 MiB, including L1/L2 tables, partial masks, fault/launch tail and the
expanded index stream. The measured maximum consumes 186.67 MiB. Even
assigning a 2-KiB coverage mask to every one of those 11,906 pages and
adding the maximum admitted index stream stays below 256 MiB. CPU tests
check that formula and refusal beyond the cap before backing reads. The
limit is not per-process/title policy and never widens MAP permissions.
This deliberately retains the reviewed complete readable-MAP model;
it does not claim reachability tracking or better transfer performance.
The known S24 layouts fit; a larger context still gets the named refusal.

## Selectable private captures

**READ:** existing `--capture DIR` alone keeps `draw-frame.opgpdump` for
the first direct-draw submit. New optional
`--capture-draw-class rectangles` instead saves, once per run:

- `draw-strip-auto.opgpdump`: first submit containing prim 6 / AUTO count 4;
- `draw-strip-offset2.opgpdump`: first submit containing prim 6 / OFFSET_2 count 30.

Selection uses effective state, not shader/program identity. Captures contain
all original submit IBs and a bounded complete MAP/backing snapshot,
including dynamically addressed constants, vertex buffers and fetch code.
They preserve original MAP attributes, backing offsets and alias identity.
Write-only backing is snapshotted through the host Backing service without
adding GPU read permission. The state seed restores known pre-submit
registers and packet index/instance state before the original submit.
The seed is marked with submit_id 0 and performs no draw/label. Captures
are submit snapshots with the original flip_token, not an atomic displayed
frame or a console reference image.

Bounds: 256 MiB of mapped bytes, 65,536 MAPs, at most 128 matching capture
attempts and two selected files; encoded dumps are capped at 272 MiB.
Aliases are deduplicated by backing interval. A nested IB selection is
refused, not silently truncated. Original 512-KiB/4,096-record IB
observation limits are unchanged. Capture status/errors go to a separate
`dependency-captures.jsonl`, preserving the existing IB manifest schema.
Capture is opt-in and synchronous before the submit; copying/writing a
large snapshot can increase that submit's latency. Failure is recorded,
never represented as a complete dump. Files belong in the private run's
`opgpu-ibs/` directory; nothing from them is checked into git.

## Validation and supervisor reproduction

**MEASURED (worker, CPU):** runtime 68 pass / 16 ignored; Vulkan lifecycle
2 pass; compiler named-error 7 pass; buffer-rule named-error 1 pass; S24
harness 15 pass. Runtime/Vulkan all-target clippy and compiler-library clippy
with `-D warnings` pass, and the backend builds. The private startup
admission test also passes separately. The new synthetic VS/fetch agrees with the
interpreter. Native/spill modules validate through `spirv-val --target-env
vulkan1.1`, including uniform VCC, full/flat interpolation, centre/centroid,
P1 intermediate and nonunit-W variants. CPU tests check selected capture
replay with inherited state/aliases, index element offsets and strip
winding/provoking selection, refusal labels, and the mirror bound.
Ignored tests compile; no Metal/Vulkan execution, S24 rerun, captured
rectangle compilation or captured nonuniform-pixel result is claimed.

**MEASURED:** the successful deadline run's ISO contains `opgpu.ko` with
SHA-256 `8169c200fb5c9d17325ed1e6b2fc8e8d9b6d2f66e36d8b711ae314f8c813be7e`,
matching its `opgpu-launch.json`. The older scanout module has a different
hash. The command below deliberately reuses the successful run's modules,
including its 60-second SUBMIT completion budget; no kernel rebuild is needed.
Both existing private startup CPU tests pass separately.

Run from this worktree in the supervisor's Metal session:

```sh
RUSTC_WRAPPER= cargo build --offline --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-rects-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-rects-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label rectangles --wait 180 \
  --module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/orbis.ko \
  --opgpu-module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/debug/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-rects-s24/frames \
  --opgpu-capture-draw-class rectangles
```

Synthetic GPU tests (device failures are failures, never converted to skips):

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws rectangles_interpolate_blend_and_preserve_eop -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws vintrp_p1_and_p2_have_distinct_results_and_perspective_weights -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws rectangle_flat_last_and_linear_inputs_follow_state -- --ignored --exact
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws direct_buffer_fetched_triangle_reaches_guest_pixels_before_eop -- --ignored --exact
```

For each of the two files produced under
`/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/`, run:

```sh
OPGPU_RECT_FRAME=/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/draw-strip-auto.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_rectangle_shaders_validate_without_gpu -- --ignored --exact --nocapture
OPGPU_RECT_FRAME=/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/draw-strip-auto.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_rectangle_headless_replay_changes_nonuniform_pixels -- --ignored --exact --nocapture
OPGPU_RECT_FRAME=/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/draw-strip-offset2.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_rectangle_shaders_validate_without_gpu -- --ignored --exact --nocapture
OPGPU_RECT_FRAME=/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/draw-strip-offset2.opgpdump RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml --test draws private_rectangle_headless_replay_changes_nonuniform_pixels -- --ignored --exact --nocapture
```

The CPU private test validates actual buffer-only strip programs, skipping
MIMG programs explicitly. The GPU replay requires an executed strip class,
no class/budget/compile/blend/depth refusal, changed visible pixels and
more than one distinct RGBA pixel. It prints only draw count, distinct/
changed-pixel statistics and FNV-1a-64. Record those measured results here
when available; no invented golden hash is supplied. Texture draws remain
named refusals, so a successful result establishes only buffer rectangles.
A selected submit containing only texture strips will correctly fail the
buffer-only check and require a later dependency snapshot.

CPU reproduction:

```sh
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/runtime/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/vulkan/Cargo.toml
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn-spirv/Cargo.toml --test errors
RUSTC_WRAPPER= cargo test --offline --manifest-path graphics/gcn-spirv/Cargo.toml --test buffer_rules named_errors -- --exact
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/runtime/Cargo.toml --all-targets -- -D warnings
RUSTC_WRAPPER= cargo clippy --offline --manifest-path graphics/vulkan/Cargo.toml --all-targets -- -D warnings
python3 -m unittest discover -s tests/orbis -p test_syscore_explore.py
```

## Proposed chapter 09 amendment (not applied)

> Buffer-only triangle strips and OFFSET_2 draws use MAP-backed GCN fetch
> subroutines, expanded triangle indices, explicit parameter triples and
> separately evaluated VINTRP P1/P2. Centre and centroid coincide only for
> the admitted centred single-sample pipeline; other sampling/parameter
> controls remain named refusals. Enabled blend `0x65010504` uses source
> alpha RGB and separate ONE / inverse-source-alpha alpha addition.
> Z_WRITE_ENABLE without a bound DB target creates no host depth write.
> The complete readable-MAP mirror has a global 256-MiB limit including
> metadata/index data, justified by measured 176–186-MiB S24 MAP sets.
> Selectable private strip-submit captures preserve pre-submit state,
> MAP permissions and backing aliases for headless replay. Actual firmware
> rectangle compilation and nonuniform-pixel results must be recorded
> before this implementation counts toward T5; image shaders still need 8e.

## Initial Git handoff

The authorized `git add --` of the thirteen changed paths failed before
staging with:

```text
fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-rects/index.lock': Operation not permitted
```

No commit or push ran. All changes remain in this worktree. Suggested
branch commit message: `Add buffer-only rectangle draws and selectable dependency captures`.
The remaining evidence is the supervisor's Metal tests and new rectangle
captures; the worker did not invent firmware pixels or a completion claim.

## Metal follow-up: resident targets and export correction

2026-10-26, parent `5035160`, still on `t5/rects`. No architecture/ADR or
protocol change. This section supersedes the initial unmeasured capture
status and commands above.

**READ (supervisor's Metal run):** eight GPU tests passed; smooth and flat
rectangle tests failed. S24 completed 218 submits in 180 seconds with 21
executed draws, two `skipped_target_count`, one `skipped_viewport_clip`,
one submit error and uniform black frames. The backend was a debug build.
No successful GPU result for this follow-up has been measured in the worker
sandbox, which has no Metal access.

**MEASURED (CPU regression):** compressed EXP supplies packed RG and BA in
raw source slots **0 and 1**. GraphicsAbi incorrectly unpacked slots 0 and
2; slot 2 is unused by that instruction and the synthetic shader's encoding
names VGPR0 there. Its barycentric bits became blue/alpha. The fix uses
slot 1. The new CPU regression evaluates the actual export hook's emitted
SPIR-V constants, unpack, component extracts, vector construction and
output store. Distinct packed RG/BA and poisoned unused slots make the old
implementation fail. This is the demonstrated cause in the output path;
Metal must still confirm both reported failures are resolved. PARAM0/1
locations, SPI offsets, per-channel VINTRP, flat triples and the separate
perspective/linear barycentrics retain their existing mapping and GPU
analytic tests; their correctness is not inferred from spirv-val alone.

**MEASURED (supplied private capture):**
`/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/draw-strip-auto.opgpdump`
is 198,220,080 bytes. CPU replay succeeds. Its three draws are AUTO
list/count 3 with clip 0, AUTO list/count 3 with clip `0x80000`, and AUTO
strip/count 4 with clip `0x80000`, all with one target. The strip's actual
37-dword VS, 12-dword fetch subroutine and 57-dword PS now compile and pass
`spirv-val --target-env vulkan1.1`, for native and register-array variants.
No captured 160-dword PS or OFFSET_2 program is available here.

Two additional compiler boundaries surfaced when compiling those actual
programs:

- In-place VINTRP P1 must sample its source before overwriting it. AMD's
  [GPUOpen RE ENGINE GDC 2019 listing](https://gpuopen.com/gdc-presentations/2019/gdc-2019-s4-optimization-techniques-re2-dmc5.pdf)
  emits this form, as does the [LLVM interpolation lowering](https://reviews.llvm.org/D94746).
  The interpreter and recompiler admit P1 in-place; a CPU interpreter test
  checks its numeric result. P2's source/destination alias restriction stays.
- A bounded scalar-buffer load may initialize SGPRs that have no old launch
  value. The graphics ABI now admits the in-range load and terminates the
  invocation with `skipped_undefined_scalar_buffer_oob` if the OOB path
  would need an undefined old SGPR. The shared compiler's default remains
  strict. No live undefined value is replaced with zero.

**READ (clip state):** `PA_CL_CLIP_CNTL.DX_CLIP_SPACE_DEF`, bit 19, selects
0..W clipping. It is now admitted and omits the GL -W..W to Vulkan 0..W
homogeneous Z remap. Every other previously refused clip bit remains
refused. Native/spill compilation and the state gate have CPU coverage;
an ignored GPU test checks negative homogeneous Z is clipped only in DX
mode. This addresses the observed viewport refusal without disabling it.

**MEASURED (missing OFFSET_2 and the submit error):** the stopped backend
log records 24 DRAW_INDEX_AUTO packets (22 list/count 3, two strip/count 4)
and **no DRAW_INDEX_OFFSET_2 packet**. The dependency manifest has one
successful AUTO dump and no capture-budget failure. The selector's authored
CPU test still dumps and replays both classes. Selection now also requires
a nonempty CB target, avoiding a CB-disabled setup draw consuming a class.
A longer/faster run is needed to reach the OFFSET_2 class; this run provides
no evidence of a lost OFFSET_2 dump.

The sole error is request sequence 48770, context 2, submit 206:
`BadPacket` at `0x100010114c`, reporting one register outside the windows
at dword `0x8828`. In the saved root IB 5 (base `0x1000100900`, 756 dwords),
that byte offset 2124 is the **CB_COLOR0_INFO payload** of a valid
SET_CONTEXT_REG, not a header. All nine saved IB bodies match their
separate IB captures; CPU no-draw replay parses the entire submit. The
saved IB 5 FNV-1a-64 is `8660b62b5a42fefb`. The original live executor did
not fingerprint its consumed snapshot, so a changed live command buffer
cannot be distinguished from another live-only cause from these artifacts.
There is no justified parser patch or success claim. The executor now logs
the consumed IB base/length, fault packet offset and FNV-1a-64 on an error;
the CPU capture audit prints comparable hashes without bytes. Use those to
compare a recurrence. The error still stops walking and withholds later
labels/completion.

### Residency, ordering and coherence

**READ (implementation review):** DrawEngine retains one resolved target
in a Vulkan image across consecutive draws. The first use reads/detiles and
uploads once. Each draw copies the committed image to a scratch image and
renders with LOAD/STORE there. Only a completed, checked shader status
commits by swapping the images. A named refusal leaves the committed image
unchanged. A real shader/device fault stops the submit; the faulting draw never
commits. Before the ERROR event, the completed prefix is published,
preserving the previous immediate-writeback behaviour. Unconfirmed GPU
completion still exits without any publication or resource teardown.

Publication reads back the committed image, tiles it into the original
backing bytes (preserving padding), checks MAP writes and publishes memory
**before** WRITE_DATA/label/EOP callbacks, waits, explicit CPU barriers,
next IB fetch, submit completion, or error publication. A target/context change also flushes.
Successful submit completion therefore precedes any dependent flip with all
its target writes published. Labels have their original packet positions;
there is no early acknowledgement or asynchronous GPU execution. The
existing unconfirmed-fence `_exit(70)` ownership boundary retains heap,
images and submission resources without teardown.

A later shader may read a dirty target as a scalar/vertex buffer, including
through another MAP alias. Direct host-visible code/user-pointer/index
ranges trigger an early flush. Every translated shader word read also
checks all readable VA aliases of the resident target. A hit withholds the
scratch result, flushes the committed target and retries once with a fresh
mirror. The alias table is bounded to 256 merged ranges; more ranges force
publication before each following draw instead. This preserves dynamically
loaded descriptors without requiring a guessed resource reachability set.
The push block remains 96 bytes: alias table pointer/count are at 48/56,
inside its previously reserved space. The table occupies at most 4096 bytes
of the existing 16-KiB launch/fault tail, away from launch SGPRs.

The CPU-write coherence rule is explicit: synchronized guest CPU access
uses the labels/completion and barriers above. Shader code and readable
MAP bytes are read anew for each draw; exact byte comparisons detect guest
writes even when no DIRTY notification exists. A completed Vulkan BDA heap
allocation is leased again, and unchanged 16-KiB chunks reuse its uploaded
contents. Changed chunks, changed pointer tables and indices upload;
context/allocation-generation changes force a complete upload. MAP tables
and byte-coverage masks are rebuilt, so ATTR/UNMAP/remap never retain stale
permissions. The GPU-written status word is reset explicitly each draw;
launch SGPRs are also written explicitly.

Resident target backing is compared with its baseline at each draw. An
observed CPU change causes publication/reload, merging changed guest bytes
over the pending image before publication. As in the preexisting copy
model, concurrent **unsynchronized** CPU writes have no atomic-snapshot
promise; an equal-value racing write is unobservable without dirty events.
No CPU-write notification or protocol feature is invented. All MAP bytes
are still read on the CPU each draw; this is incremental GPU mirroring,
not a claim that CPU copying has vanished.

**MEASURED (cost and bounds):** this replay snapshot has 47,563 readable MAP
fragments, 195,078,864 readable bytes, 11,907 mirrored pages and nine root
regions. The mirror including metadata/tail is 195,837,952 bytes, explaining
why 128 MiB could not work. Those replay counts include the generated
state-seeding IB MAP (one additional page/root), adding 98,304 mirror bytes
over the previously measured live 195,739,648-byte layout. The prior
justified 256-MiB bound remains,
including expanded indices; no further budget increase is made. Sorted MAP
lookup/insertion and PageImages overlap lookup remove linear/quadratic
scans over those fragments while retaining complete permission/extent
checks before reads or writes.

Tiling now copies linear rows or precomputed contiguous runs inside unsplit
8×8 tiles, calculating the global address once per tile. Tile-split layouts
retain the exact general path. The differential CPU test compares whole
buffers, slices and cropped dimensions against the independent scalar
address loop for every admitted tile slot/element size; AddrLib tests also
pass. Measured on the supplied 1920×1088, 8,355,840-byte target:

| CPU operation | Debug | Release |
|---|---:|---:|
| New detile | 20,408 µs | 2,223 µs |
| Scalar detile oracle | 374,289 µs | 18,298 µs |
| New retile | 18,497 µs | 1,705 µs |
| Full readable-MAP mirror build | 114,461 µs | 17,241 µs |

Private CPU replay/compile fell from 12.63 seconds before the MAP/PageImages
changes to about 0.4 seconds. These are individual worker CPU measurements,
not a prediction of live throughput. S24 should use **release**: its backend
validation, launch and help now default to `target/release/opgpu`. An
explicit `--opgpu-backend` still overrides that choice. Live logs include
cumulative target loads/readbacks, uploaded bytes and feedback retries;
the per-draw phase formerly labelled retile/writeback is now resident commit.

### Follow-up validation and exact commands

**MEASURED:** all 72 default runtime CPU tests pass (23 ignored). Vulkan
ownership tests, interpreter VINTRP
tests, recompiler named-refusal tests, AddrLib/tiling tests and 15 S24 Python
tests pass. Runtime/Vulkan clippy use `--all-targets -- -D warnings`.
The release opgpu binary builds offline. On the supplied capture, CPU
class/IB auditing, actual shader compilation, mirror profiling and scalar
versus bulk target-copy comparison pass. No private bytes or pixels were
added to git. GPU residency, the two failing pixel tests, new clip-state
pixels and a new S24/nonuniform replay remain for Metal validation.

New ignored GPU regressions cover two resident draws and incremental
uploads, blend accumulation, refusal rollback, real fault withholding,
EOP writeback; dynamic target feedback through a table-loaded descriptor;
and a CPU vertex-buffer mutation after a mid-submit EOP. The last verifies
publication at that boundary and detection/upload of the changed page.

Run the entire ignored draw suite, including private startup and rectangle
replays, on the supervisor's Metal machine:

```sh
OPGPU_DRAW_FRAME=/private/tmp/t5-draws-s24/runs/inventory/opgpu-ibs/draw-frame.opgpdump \
OPGPU_RECT_FRAME=/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/draw-strip-auto.opgpdump \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --test-threads=1 --nocapture
```

CPU-only reproduction of all four private rectangle checks:

```sh
OPGPU_RECT_FRAME=/private/tmp/t5-rects-s24/runs/rectangles/opgpu-ibs/draw-strip-auto.opgpdump \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  private_rectangle_ -- --ignored --skip private_rectangle_headless_replay_changes_nonuniform_pixels --nocapture
```

S24, with the known 60-second completion-budget modules and release backend:

```sh
RUSTC_WRAPPER= cargo build --offline --release --manifest-path graphics/runtime/Cargo.toml --bin opgpu
MAKEOBJDIRPREFIX=/private/tmp/t5-rects-fixes-obj python3 tests/orbis/syscore_explore.py \
  --private-lock --out /private/tmp/t5-rects-fixes-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label resident-release --wait 180 \
  --module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/orbis.ko \
  --opgpu-module /private/tmp/t5-sup-submit-completion/runs/submit-deadline/iso/opgpu.ko \
  --opgpu-draws --opgpu-frames /private/tmp/t5-rects-fixes-s24/frames \
  --opgpu-capture-draw-class rectangles
```

For each newly produced AUTO/OFFSET_2 dump, set `OPGPU_RECT_FRAME` to its
path and run the CPU command above, then the headless GPU pixel test:

```sh
OPGPU_RECT_FRAME=/private/tmp/t5-rects-fixes-s24/runs/resident-release/opgpu-ibs/draw-strip-auto.opgpdump \
RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_rectangle_headless_replay_changes_nonuniform_pixels -- --ignored --exact --nocapture
```

Replace `draw-strip-auto.opgpdump` with `draw-strip-offset2.opgpdump` for the
second class if it was reached. The pixel test reports only hashes and
statistics and requires nonuniform changed visible pixels, an executed
strip and no rectangle admission/compile/budget refusals. This follow-up
does not manufacture a golden firmware hash.

### Current proposed chapter 09 amendment (not applied)

> Compressed FP16 MRT exports unpack raw EXP source slots 0 (RG) and 1 (BA).
> Buffer-only strip parameter interpolation remains explicit P1/P2 over
> exported PARAM triples and the launched perspective/linear barycentrics.
> P1 may overwrite its barycentric source; bounded scalar loads with no
> defined old destination admit the in-range case and refuse the OOB case.
> DX_CLIP_SPACE_DEF preserves the actual 0..W homogeneous clip volume.
> The draw executor keeps a committed and scratch Vulkan colour image;
> only validated completed draws commit. Guest publication occurs before
> labels, waits, CPU barriers, IB fetches, target changes, completion and errors,
> retaining original packet ordering and completed-prefix writes. Dynamically addressed buffer reads
> of a resident target force exact publication/retry through all MAP aliases.
> GPU mirror pages reuse completed allocations only after exact byte
> comparison; MAP permissions are rebuilt per draw and guest CPU writes
> synchronized by the existing labels/barriers remain coherent. No atomic
> snapshot is promised for unsynchronized CPU races. The 256-MiB per-draw
> mirror limit remains justified by measured 195,837,952-byte snapshots.
> Runtime and tiling changes require Metal pixel/ordering regressions and
> captured nonuniform statistics before they count toward T5.

### Follow-up Git handoff

The authorized staging attempt failed before a commit could be made:

```text
fatal: Unable to create '/Users/mikolajmikolajczyk/src/orbkit-dev/openprospero/.git/worktrees/openprospero-rects/index.lock': Operation not permitted
```

All 18 changed files remain unstaged on `t5/rects`; no push ran. Suggested
commit message: `Fix rectangle FP16 exports and retain coherent draw targets between boundaries`.
Architecture/ADR directories and prohibited source/build directories are
unchanged. No GPU pixel or live throughput result is claimed.

## Interpolation fixture correction after rebase onto 245bfc8

**READ (supervisor, Metal):** 19/21 ignored draw tests passed, including
captured nonuniform rectangle replay. The remaining P1/P2 and flat/linear
tests fail in their shared P1/P2 fixture; the preceding flat-last assertion
passes. This is new measured evidence for the runtime's rectangle path.

**MEASURED (worker CPU):** before the correction the interpreter exports
packed RG `39e03af0`, BA `00000000` for the unit-W probe: expected R/G are
0.8671875/0.734375, but alpha is zero. The authored fixture used inline
integer 1 as the float input to FP16 packing. This becomes zero alpha and
blends over the destination, contradicting its opaque-colour oracle.
Changing that instruction to inline float 1.0 gives BA `3c000000`.
The nonunit-W probe gives RG `3a4a3b6e`, BA `3c000000`, matching the analytic
perspective weights. A CPU test checks both R/G halves against independent
RTZ conversion and requires alpha 1.0. Expected/actual pixel diagnostics
now precede the Metal assertions. No tolerance or production interpolation
mapping was changed: the demonstrated defect is the fixture's alpha.
Metal reruns of both original tests remain required in this sandbox.
