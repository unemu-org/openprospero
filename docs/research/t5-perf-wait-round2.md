# op-xe1.17: unsuccessful trials and attachment-cache correction

2026-10-27. Committed reference: `f8b2a2f`; branch `t5/perf-wait`.
No commit, push, bead closure, architecture change, or firmware material.
Private captures, source snapshots, shader exports and logs remain outside Git.

## Supervisor's Metal measurements

`/private/tmp/t5-perf-r2-steps.sh` ran the same 72-draw r10 replay with one
warmup and 30 measured submits per trial. Steps were cumulative. These are
means parsed from the individual non-warmup `bench` lines, in milliseconds:

| Trial | Tracked submit | Fence wait | Tiling | Refresh | Volatile submit | Upload MB/submit |
|---|---:|---:|---:|---:|---:|---:|
| Committed base | 747.98 | 226.04 | 247.92 | 62.31 | 820.23 | 199.07 |
| 1: attachment snapshots/row retile | 774.06 | 227.25 | 233.18 | 60.86 | 847.85 | 199.07 |
| 2: compact exact integer textures | 797.23 | 245.74 | 218.64 | 64.53 | 899.65 | 49.77 |
| 3: fused typed buffer loads | 808.72 | 215.53 | 237.18 | 69.89 | 902.27 | 49.77 |
| 4: packed RGBA8 gather | 756.59 | 211.21 | 217.68 | 63.24 | 792.64 | 49.77 |

MB is decimal. Every warm submit updated six images. No GPU timestamp queries
were enabled in this matrix (`gpu_draw_ns` and `gpu_batch_ns` are zero).
Fence wait is a CPU clock, not isolated GPU execution time. These trials do not
establish an improvement in total tracked replay time.

1. **Attachment work was only partly avoided.** Every trial still loaded 21
   colour and 18 depth attachments, hit the decoded cache only 14 times, decoded
   136,937,472 attachment bytes and re-tiled 174,342,144 bytes per submit.
   The old cache cloned both complete vectors on every LOAD and copied them
   again on publication. It keyed depth snapshots by the cropped render extent,
   so different cropped views of the same plane retained stale independent
   copies. Row selection did not reduce retiled bytes in this workload.
   Attachment colour/depth tiling averaged 79.75/97.36 ms in step 1.
   Moreover, its tiling clock omitted LOAD component swapping and snapshot
   copies. The apparently smaller tiling number was not a complete CPU saving.
2. **Compact upload selection did trigger.** Uploads fell by exactly four,
   199,065,600 to 49,766,400 bytes. Native-image preparation fell from 56.07 to
   41.66 ms versus step 1, while fence wait rose by 18.49 ms. Conversion moved
   back into the fragment shader; reduced transfer volume did not produce a
   total improvement. The fence clock alone cannot quantify that shader cost.
3. **The fused shader load path did trigger; native vertex input did not exist.**
   Offline generated MSL for two hot vertex modules shrank from 147,494 to
   115,038 bytes and 222,582 to 177,426 bytes. Fence wait fell 30.21 ms versus
   step 2, but tiling plus refresh grew 23.91 ms, and the remaining CPU/driver
   work grew too. There is no end-to-end win, nor timestamp evidence assigning
   the entire wait reduction to the vertex shader. This trial never selected
   `VkVertexInputBindingDescription` for any V#.
4. **Packed gathering did trigger.** Two RGBA8 fragment modules changed from four
   component gathers to one packed gather; a third module already used one.
   Fence wait fell only another 4.32 ms versus step 3. Total tracked time
   returned close to the committed baseline, without beating it. Step 4's
   comparison against step 3 is not evidence that the cumulative trial beats
   the baseline.

The unreported remainder `submit - wait - tiling - refresh` was 211.71 ms at
base, then 252.77, 268.32, 286.12 and 264.46 ms. It includes staging, recording,
readback, writeback, allocation, cache operations and other execution work.
The old logs cannot split that remainder, and do not establish thermal or
unified-memory contention as a cause. The next harness prints the existing
staging/record/readback/writeback counters explicitly.

The default replay uses tracked `PageImages`; it does not force volatile
refresh. Volatile mode intentionally hides generations, revision and change
history. Its mean refresh costs were 122.85, 133.61, 147.80, 154.99 and 130.97 ms
respectively, compared with 62.31, 60.86, 64.53, 69.89 and 63.24 ms tracked.
Live RAM also lacks reliable external-write generations, but replay restores
the captured admission pages before every iteration, outside the timed interval.
That reset is different from live animation; neither replay mode is a measured
live UI frame rate.

The host shader inventory found six 52,374-vertex depth draws with 44 main-program
`tbuffer_load_format_xyz`, 17 `buffer_load_dword` and one `s_buffer_load_dwordx16`;
and twelve colour draws with 44 `tbuffer_load_format_xyzw`, 26
`buffer_load_dword` and two `s_buffer_load_dwordx16`. These are static main-program
counts, not dynamic transaction measurements. Depth runs one guest VS per host
invocation. The exact triangle coefficient ABI runs the colour guest VS for
three triangle corners per host invocation. Both passes therefore still execute
substantial VS work. A single conventional vertex input does not supply those
other two corners, and a static typed-load count does not establish that a V# is
a plain strided vertex stream. No output cache across those draws was introduced.

## Round 3: corrected cache also rejected

The next candidate used shared `Arc<Vec<u8>>` snapshots and one decoded plane
across cropped depth views. The supervisor measured baseline 842.86 ms/submit
(median 835.70) and cache 921.78 ms (median 956.32). Decode hits increased from
14 to 26, attachment detiling fell to 86.80 MB, but total time regressed. Tiling
fell 277.99 to 257.48 ms while refresh rose 72.02 to 81.44 ms, staging 52.43 to
63.52 ms, and writeback 57.06 to 87.15 ms. GPU wait stayed near 240 ms. The
normal timestamp pass measured 198.63 ms in draws and 240.93 ms in complete
GPU batches. Static CPU decode microbenchmarks did not predict submit benefit.

The same baseline had measured 747.98 ms in round 2. These sequential trials
show substantial machine variability; small changes cannot establish a win.
All attachment cache, snapshot sharing, row retile, read-only depth-download
elision, compact upload, shader fetch fusion, addressing and packed gather
experiments have now been removed. Their frozen sources remain under
`/private/tmp/t5-perf-r{2,3}-*` for attribution. No performance experiment from
those rounds remains enabled. Native exact filtering, float snapshots and
bit-identity tests remain as committed in `f8b2a2f`.

## Round 4: ordered replay and stage diagnostics

The old single-submit replay restored captured RAM before every iteration.
It used r10 submit 564, which executes 72 draws; the supervisor's live reference
is a 24-draw submit. This difference and admission restoration must be resolved
before treating the replay's target traffic as a live performance problem.

The new entry point is:

```sh
graphics/tools/bench-sequence.sh
```

It discovers consecutive IDs in `dependency-captures.jsonl`, deduplicates class
captures of the same submit, and audits state continuity without a GPU. Available
windows are r10 562–565 and r11 531–533. The CPU audit finds 24 mismatching state
fields before r10 submit 565; the script reports this and excludes that suffix.
It never fixes the mismatch by reseeding registers. R10 562–564 and r11 531–533
pass the continuity check.

Within an ordered window the renderer, runtime, maps and RAM persist. Each next
captured admission is compared with current RAM, with only differing 4 KiB runs
written. Matching GPU output retains its bytes and generations. State must
already match the captured seed; the seed is used for validation only after the
first submit. Large incoming snapshots are dropped before timed GPU execution.
Preparation I/O/comparison time is reported separately.

The finite capture window cannot be wrapped from its last submit to its first
and called a consecutive live run. The script instead runs a full untimed
window to warm pipelines, then independent windows with an untimed first-submit
prefix. Only the subsequent consecutive submits are measured. It defaults to
five measured windows. This supplies repeated samples without fictitious
chronology or a memory reset between measured neighbours.

Default backing capabilities match live `RamBacking`: no external-write
generations, revision or change history. Set `OPGPU_SEQUENCE_TRACKED=1` for a
tracked control. Other options are `OPGPU_SEQUENCE_DIR` (capture directory),
`OPGPU_SEQUENCE_WINDOWS`, and `OPGPU_SEQUENCE_PREFIX` (external output prefix).
The default directory is the supervisor's external r10 capture directory;
all outputs default to `/private/tmp/t5-perf-r4-sequence-*`.

After the audit, the same script runs all 56 public GPU tests with normal
semantics, ordered throughput without timestamp serialization, then three
separate timestamp modes: normal, cheap fragment shader, and rasterizer discard.
Every draw timestamp includes the Vulkan pipeline handle and a stable fingerprint
of the original shaders and fixed state. The fingerprint is computed before
substitution so cross-process handles cannot misidentify matching pipelines.
The report groups by original pipeline, vertex count and extent.

The cheap fragment shader loads every original user varying, hashes their bits
and writes a simple colour. This retains the VS coefficient interface and avoids
making the colour VS's other corner executions dead just because a constant FS
ignores all varyings. It preserves `EarlyFragmentTests` when present. It does not
sample textures or run the guest FS. Rasterizer discard can still let the driver
remove unobservable VS output work; it provides a lower bound. Both diagnostic
modes change outputs, including intra-submit depth/occlusion, so small differences
are not precise independent VS/FS stopwatch measurements. Neither mode is
selected by the live runtime or correctness tests.

The report compares measured 24-draw submits with the supplied live reference:
staging 11, wait 221, tiling 58, refresh 50, writeback 14, other 35 ms. It prints
agreement/disagreement, rather than rescaling by draw count or forcing a match.
An independent parse of the live r24b backend log found 996 zero-new-pipeline
24-draw submits: mean execution 383.07 ms; staging 11.88, wait 214.49, tiling
55.95, refresh 46.43, writeback 14.29, other 33.91 ms. The historical live revision
and current exact-filter implementation differ, so changed GPU time is possible.

Admission snapshots do not identify CPU writes separately from preceding live
GPU output. Boundary reconciliation guarantees the captured inputs, but any
necessary correction of divergent GPU output is counted with guest updates.
The report exposes compared/matching/patched bytes and states this limitation.
If no 24-draw workload exists in the retained window, or its phases disagree,
matching live fidelity remains unconfirmed; no optimization conclusion follows.

Local release checks: runtime library 56 passed, draw-host 67 passed, no-draw 33
passed, CLI five passed; Vulkan CPU tests 11 passed. The new reconciliation test
checks that equal GPU bytes preserve generations and one changed byte updates
only its 4 KiB run. The fragment diagnostic validates with `spirv-val` and retains
the original varying decorations for software and native public fixtures. A
synthetic report check verifies time units, pipeline alignment and phase matching.
GPU execution still requires the supervisor's Metal environment.

Beads storage remains inaccessible in this sandbox: `bd prime` reports
`embeddeddolt: open db: ... openat LOCK: operation not permitted`. No bead was
closed or synchronized.

## R5: kept vector fetch and UNORM weighting

The supervisor ran `/private/tmp/t5-perf-r5-steps.sh` on Metal. All three
`*-public-gpu.log` files explicitly report **56 passed, zero failed**. These
include native/software/interpreter bit comparisons, the contiguous/swizzled
formatted-vector fixtures, exact mapped-tail faults and descriptor OOB zeroes.
The UNORM optimization has not relaxed any bit-equality assertion.

| Ordered submit | Original R5 base | + vector fetch | + UNORM weighting |
|---|---:|---:|---:|
| 563, 12 draws, ms | 260.496 | 225.907 | 231.534 |
| 564, 72 draws, ms | 833.223 | 759.755 | 779.919 |
| 564 wait, ms | 236.175 | 172.784 | 169.666 |
| 564 tiling, ms | 253.669 | 250.756 | 251.785 |
| 564 refresh, ms | 122.074 | 120.967 | 128.313 |
| 564 other, ms | 125.603 | 122.959 | 132.049 |

Per-draw timestamp means, original -> vector -> weighting, ms:

- Wave pipeline `08465d7b`: 11.192 -> 6.782 -> 7.109.
- Wave pipeline `cabb80b2`: 10.538 -> 6.289 -> 6.490.
- Full-screen `0f72e707`: 6.671 -> 6.538 -> 5.030.
- Full-screen `92c6e46c`: 2.435 -> 2.342 -> 2.328.
- Depth-only `61dba9fb`: 0.681 -> 0.355 -> 0.396.

Both changes are kept at the supervisor's request. The second improves its hot
fragment pipeline; its total-submit comparison is within this machine's noise.

Formatted 32-bit XY/XYZ/XYZW loads share descriptor decoding, bounds and base
address arithmetic. An optional ABI hint supplies a checked contiguous host
span; swizzle, wrapping offsets, holes, feedback and hint misses retain the
ordered scalar path and its first-fault behavior. Inspection of generated MSL
also motivated a conservative natural-alignment/padded-span guard: `uint3` has
`uint4` size/alignment. Four-byte-offset and exact-tail inputs fall back to
scalar loads. The R6 comparison has this same guard in both arms and expands
the public vector GPU gate to include four-byte-offset inputs.

The specialized positive UNORM8 RGBA bilinear path keeps four component gathers,
CPU-exact float conversion, 1/256 coordinate weights, arithmetic order and
NoContraction. It vectorizes the four channels and computes inverse weights
once per axis. Nonnegative finite UNORM8 cannot need signed-zero, NaN,
denormal or cancellation repairs. Other formats retain those repairs. A CPU
oracle checks all 256 squared byte pairs at all 257 weights and 65,536 bilinear
cases against the software unit, in addition to the unchanged GPU bit gates.

## R6: publication boundaries and CPU attribution

R5's retained-weighting timestamp trace for measured submit 564 contains:

| Publication | Count | Targets | Tile ms | Guest bytes written, MB |
|---|---:|---|---:|---:|
| EOP label | 6 | 1920x1088 colour A and dirty D16 B | 36.304 | 78.078 |
| Attachment switch | 6 | 2048x1152 depth-only B | 20.276 | 28.312 |
| ACQUIRE_MEM | 6 | colour A; D16 B is read-only | 19.066 | 7.154 |
| EOP label | 9 | 1920x1088 colour B | 15.916 | 52.982 |

A is VA 70877446144. B is 68492984320 for 564 and 68484628480 for 563.
B's allocation is reused as depth and colour, so deleting all depth stores
would corrupt subsequent guest-byte colour loads. The 15 EOP label publications
are guest-visible and must remain. ACQUIRE_MEM precedes a full-screen consumer
of A; dropping its store without providing that consumer the correct bytes
would also be wrong. The existing barrier publication contract is retained.

The table's 91.562 ms is publication re-tiling in a timestamp pass. It is not
the full 251.785 ms normal-throughput tiling clock, which also includes target
LOAD detiling, component ordering and native image detiling/float expansion.
R6 reports those separately instead of attributing that entire clock to stores.

The candidate defers only a proven depth-only -> same-plane, read-only depth
handoff. A successful validated prepass retains its owned linear result and
original full extent. The next colour draw copies the required crop directly
instead of publishing and detiling it again. CB aliases, another context,
another depth layout or further depth writes cannot take this path. Held depth
aliases participate in command/host-read dependencies, buffer feedback and
texture admission. Every ordinary flush publishes held depth before proceeding:
barrier, alias consumer, label, wait, fault recovery and submit completion.
The original full allocation, including columns/rows outside the crop, remains
authoritative at that publication. This is one outstanding GPU result, not a
cache of prior attachments.

`depth_handoff_deferred` and `depth_handoff_publication reason=...` identify the
moved store and its destination visibility point. The latter is nested in the
ordinary `attachment_publication` totals and must not be added a second time.
Expected selection for the retained r10 window is two handoffs in 563 and six
in 564. Guest-visible publications remain; the expected saving is the depth
LOAD detile/refresh between the two passes. Total writeback volume need not fall.

Benchmark-only exclusive `sequence_other` clocks name program decode/validation,
native planning + translation + attachment validation, geometry/mirror setup,
device/target loading, heap parameters, pipeline/draw preparation, publication,
and remaining draw work. They subtract nested clocks, including Vulkan staging,
record, fence wait, readback and existing host phases. The report also exposes
log, record, readback and executor residual time; it does not silently fold the
residual into one of the named clocks. `sequence_tiling` splits colour/depth
LOAD, colour/depth publication, and native texture preparation and asserts their
sum equals the old tiling total.

Run `sh /private/tmp/t5-perf-r6-publication.sh` or the reviewable repository entry
point `sh graphics/tools/bench-publication.sh`. It freezes sources outside the
repository, builds one shared binary, runs all 56 public GPU tests once, compares
normal throughput for eager publication and the candidate, then runs **one**
candidate timestamp window. Both arms keep both R5 shader changes and the same
alignment guard/timers. The default remains live-compatible untracked backing;
`OPGPU_SEQUENCE_TRACKED=1` requests the tracked control. No per-submit RAM reset
is introduced. Changing `OPGPU_PUBLICATION_PREFIX` creates a fresh immutable
source snapshot; reusing a prefix reuses its existing sources.

The expanded existing D16 GPU test compares every label's complete colour/depth
allocation with an independently split, per-draw-published reference. It tests
both equal and cropped extents, and an intervening ACQUIRE_MEM that must prevent
handoff. A CPU test proves that held depth is published in full even if no colour
resident survives, and that alias dependencies disappear only after publication.
Local release validation: runtime library 57 passed, draw-host 68 passed,
executor 33 passed and SPIR-V library six passed. R6 Metal results are pending;
no speedup or new GPU-gate pass is claimed yet. No commit or bead closure was made.
