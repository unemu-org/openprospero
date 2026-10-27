# T5 bulk copies, publication and host phase accounting — op-xe1.13

2026-10-27, following the committed bounded-mirror/fixture rounds. No architecture,
ADR, kernel, QEMU, pins/patches or private-data file is changed. No GPU, S24 or
console run was made here; no commit or bead closure is made.

## Evidence and root causes

**Supervisor MEASURED:** all 52 public GPU tests and r10's warm compiler gate pass.
S24 r21 (`/private/tmp/t5-setup-r21-s24/runs/setup-r21`) has no BadPacket/reset,
225 MB mirror reads instead of 4.7 GB per large submit, and about 3.6 submits/s.
A 24-draw steady-state submit still takes about 480 ms, whereas staging/wait/
readback sum to roughly 48 ms. The supplied 15-second live sample is
`/private/tmp/t5-setup-r21-s24/prof-r22b.txt`; it samples the r22 process.

The sample locates two specific costs beyond Vulkan:

- `DepthFrame::load -> Layout::detile -> Layout::offset/element_index` takes
  substantial time. The existing bulk-copy implementation already handles
  unsplit micro tiles, but split depth tiles fall back to per-pixel addressing.
  D16 in slot 0 splits its 128-byte micro tile into 64-byte planes.
- `DrawEngine::run -> map_detail -> format_inner/LowerHex` accounts for 1,620
  samples at one call site alone. Each draw formats every subpage MAP before
  `report_map` discovers the same string was already reported. Inventory/refusal
  keys also format data that may never be printed.
- `GuestRam::read/write` performs one volatile operation per byte, allocating a
  span vector even for one region. `read_changed` uses a volatile byte array;
  LLVM can lower that to byte loads. Native sample sites also reread/allocate a
  full texture separately when repeated sites use the same descriptor.
- Every dirty resident interval previously retiled/stored the whole attachment
  at publication, even if the fenced GPU result matched LOAD exactly. These
  conversions and target RAM scans were absent from the Vulkan phase clocks.

## Implementation and visibility

Bulk conversion precomputes the 64-element permutation and contiguous row runs
on the stack. Each 8x8 tile resolves one base **per split plane**; local element
bits are then inserted into disjoint address bits. Split-plane bank XOR and
slice rotation still use the canonical AddrLib-derived address function.
There is no per-pixel `offset/element_index` call in any admitted bulk path.
Clipped rows, all element sizes/orders, padding and slices keep the same bytes.
This extends the existing mechanism rather than adding a conversion backend.

RAM reads/stores use naturally aligned volatile u64 words, with byte prefixes/
tails and exact native byte preservation. Fresh comparisons use eight volatile
words per cache line, then ordinary vectorizable local comparison/copy. No Rust
reference is formed over concurrently written shared RAM. A single-region fast
path avoids span allocations; fragmented accesses validate every region before
modifying the destination. Completion labels/timestamps still use the existing
atomic **release** store, never the bulk-data path. Exact generations still
skip unchanged tracked mirror pages/native resources. Live RAM has no dirty
feed, so it is always freshly checked; hashes or a guessed generation would not
justify skipping it. Guest-assisted/QEMU tracking remains deferred as described
in `t5-bounded-mirror.md`.

Native-image refresh now compares directly into its retained raw snapshot,
instead of allocating and copying an equal surface first. Each repeated T#
within one draw shares that snapshot; the table is discarded at the end of
planning. A later draw checks the backing again, including an untracked guest
store with no MAP/DIRTY notification. A failed refresh or format admission
removes the candidate cache entry, so changed raw bytes can never certify an old
host image clean. Prepared image versions remain immutable. `snapshot_hits`
counts within-draw reuse separately; existing logical hit counters remain.

The colour resident retains its loaded linear bytes (one bounded attachment,
released at the same old publication boundary). If readback equals them, no
GPU-visible target byte changed: verify MAP/backing permissions, publish prior
writes, and omit retiling and target stores. Guest CPU edits remain untouched.
For a changed result, retain the existing guest-edit merge and write only
coalesced 256-byte ranges that differ from the current guest snapshot. Depth
also omits retiling/stores for an unchanged result. Readback and completion are
not synthesized; `target_readbacks` still counts the real readback, while
`target_written_bytes` and `unchanged_publications` show the new behavior.

Draws already stay resident within batches. Changed attachments **still publish
at every existing label/EOP, flip, feedback, replacement and submit-end boundary**.
We cannot infer that a CPU will never read an attachment after a label, so this
round does not retain unpublished writes past it. Clean/no-work intervals
already bypass publication. This follows chapter 09's write-before-release and
MAP-only access rules; no scheduler/transport contract, worker or persistent
cache changes. ADR-010 therefore needs no new moving part. Architecture/ADR
files are left to the supervisor.

Expensive draw/MAP inventories and refusal detail catalogues are gated **before
formatting** by `DrawEngine::verbose`, set from the existing live `--verbose`
flag. Named counters, actual errors, compiler warnings and S24 summary lines
remain enabled. The S24 runner uses normal verbosity by default.

## Accounting

`phase=draw_batch` preserves every old field and adds:

| Field | Scope |
|---|---|
| `tiling_us` | Colour/depth/native-image tile, detile and component conversion |
| `refresh_us` | Mirror refresh, native snapshot refresh/generations and target reads/comparisons |
| `log_us` | Draw/packet execution diagnostic formatting and I/O |
| `writeback_us` | Publication comparison, CPU-edit merge and changed guest stores |
| `execute_us` | Complete synchronous runtime execution interval |
| `other_us` | Execution remainder: CP, decoding/translation, planning, allocations and untimed work |
| `phase_overlap_us` | Excess measured sum, if any, rather than silently hiding overlap/rounding |
| `summary_log_us` | Summary prefix outside execution; excludes the reporting line's own I/O |
| `target_written_bytes`, `unchanged_publications` | Actual target stores / unchanged-result bypasses |

Host timers exclude Vulkan calls. For the reported execution interval,
`execute_us + phase_overlap_us` equals the sum of the three new host phase
timers, `writeback_us`, existing Vulkan staging/record/wait/readback/compile
timers, and `other_us`. The remainder is explicit, not renamed as GPU time.
Capture/admission and presentation outside execution are not included.

## CPU measurements and validation

Single local CPU benchmark passes, synthetic data only; these are not live
throughput or Metal timing claims. Byte equality is required; wall-clock ratios
are reported, not asserted as machine-independent correctness gates.

| 1920x1080 layout | Scalar tile us | Bulk tile us | Scalar detile us | Bulk detile us |
|---|---:|---:|---:|---:|
| Split depth slot 0, D16 | 15,201 | 2,748 | 15,617 | 2,663 |
| Display slot 10, 32 bpp | 16,498 | 1,311 | 17,159 | 1,374 |
| Thin slot 14, 32 bpp | 15,800 | 2,109 | 15,810 | 2,283 |
| Micro slot 13, 32 bpp | 5,971 | 2,006 | 6,059 | 1,959 |

Unsplit layouts already had a bulk path before this round: their scalar columns
are address-oracle comparisons, not claims of a new 10x speedup there. The split
D16 scalar path is the old fallback actually removed by this change.

An 8 MiB shared-memory pass measures byte-volatile read **2,413 us**, word read
**308 us**, unchanged exact comparison **173 us**, word write **243 us**. Logs:
`/private/tmp/t5-r23-tiling-bench.log`, `/private/tmp/t5-r23-ram-bench.log`.

Default CPU checks cover AddrLib answers, bulk-vs-scalar bytes across all
admitted layouts (split planes/slices/clipped rows included), every RAM alignment
and boundary size, discontiguous regions, live stores and prevalidation failures.
Runtime regressions prove no stores/reads/conversion on an unchanged colour
result, preservation of guest edits, sparse changed publication/channel order,
permission failures, exact-generation and untracked native refresh, duplicate
site reuse and normal-verbosity refusal counters without formatting catalogues.
Validation passed: **153 runtime CPU tests**, **29 transport CPU tests**, and
**23 tiling checks including the doctest**. Both explicit CPU benchmarks pass.
The native r10 CPU audit still has 72 draws, seven shader pairs and 13 modules;
all 13 SPIR-V modules are byte-identical to the bounded-mirror round and validate
for Vulkan 1.1. Logs are `/private/tmp/t5-r23-runtime-complete.log`,
`/private/tmp/t5-r23-ram-final.log`, `/private/tmp/t5-r23-tiling-final.log` and
`/private/tmp/t5-r23-native-spv-audit.log`; candidate modules remain private in
`/private/tmp/t5-r23-native-spv`.
The new GPU-ignored empty-scissor case must execute and complete with one real
readback, zero target stores and one unchanged-publication bypass. Existing
feedback/alias, depth, fault-prefix, target resize/remap and EOP tests remain.

GPU/private replays and new live timings remain **OPEN** for the supervisor.
Shader source, pipeline keys and all admission/fault rules are unchanged.

## Exact commands

```sh
env RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/tiling/Cargo.toml
env RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/transport/vhost/Cargo.toml
env RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml

env RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/tiling/Cargo.toml \
  whole_surface_bulk_copy_benchmark -- --ignored --nocapture
env RUSTC_WRAPPER= cargo test --offline --release --manifest-path graphics/transport/vhost/Cargo.toml \
  shared_ram_word_copy_benchmark -- --ignored --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture
```

The r10 test still reports cold, enforces the unchanged two-second fresh-device
warm gate, then requires zero new pipelines on application-cache reuse. Exact
r9/r11/setup private commands remain in `t5-hybrid-textures.md`.

S24, after the GPU checks (both r9 kernel modules are unchanged):

```sh
env RUSTC_WRAPPER= cargo build --offline --release \
  --manifest-path graphics/runtime/Cargo.toml --bin opgpu

env -u OPGPU_PIPELINE_CACHE_DIR MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r23-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-setup-r23-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r23 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r23-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

Compare r21's large submits by execution/remainder, new host clocks, target
bytes/bypasses, native snapshot hits, fence/sync counts and mirror bytes. Keep
the page/text/background/last-frame check and fault/reset scan. Every capture,
frame and sample remains private. Beads is unavailable here (`openat LOCK:
operation not permitted`); no sync/close is attempted.
