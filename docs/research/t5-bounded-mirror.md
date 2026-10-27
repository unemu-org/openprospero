# T5 bounded guest-memory refresh — op-xe1.13

2026-10-27, `t5/ib-nop-tail`, following the committed Metal timing-tool round.
No architecture/ADR, kernel, QEMU, pin/patch or Sony-data file is changed.

## Evidence and result

**Supervisor MEASURED:** S24 r20a/r20b finish without BadPacket or compositor
reset, with 449/534 frames and the setup page alive at the end. Only 14
pipelines are created; cold/warm compilation is 12.0/0.27 s. Metal's system
cache now survives between processes because runtime data no longer changes
shader source. Evidence remains private under `/private/tmp/t5-setup-r20a-s24`
and `/private/tmp/t5-setup-r20b-s24`.

The remaining bottleneck is host memory refresh: about 19 submits per ten
seconds, 589 s execution during 600 s, mostly 0.5–1 s submits. The supplied
r20b submit-1219 example has 24 draws, five fence waits, 11,683 us staging,
45,158 us waiting and 5,877 us readback, but **4,681,629,696 mirror bytes
refreshed** versus about **26 MB uploaded**. `RamBacking` has no generation
tracking. Every draw previously scanned every readable context MAP, including
unrelated heaps and inactive surfaces. It already copied only changed cache
lines; scanning them all remained expensive.

**Implemented:** populate the existing mirror from a complete conservative
per-draw read set. Unknown accesses retain a named full-MAP refresh. No draw,
memory fault, packet, label, interrupt, or timing gate is skipped or weakened.

**MEASURED here, no GPU:** the private CPU replay derives the captured ordered
draw states and runs the actual full and bounded `Mirror::refresh_ranges` paths
on the same bytes. Its backing deliberately returns no revision/generation,
matching live RAM freshness semantics. Every refreshed candidate piece is
compared byte-for-byte with the full mirror. The no-output draws remain outside
these admitted resource states, as in production.

| Capture / submit | Draws | Full volatile refresh bytes | Bounded refresh bytes | Reduction | Full fallbacks |
|---|---:|---:|---:|---:|---:|
| r10 / 564 | 72 | 14,045,692,032 | 743,780,352 | 94.70% | 0 |
| r11 / 532 | 31 | 6,047,450,736 | 330,428,416 | 94.54% | 0 |
| r11 / 533 | 29 | 5,657,292,624 | 312,512,512 | 94.48% | 0 |

These are raw mirror guest reads, not total host memory traffic or new GPU/live
timings. The comparison performs no rasterization, target writeback or GPU
feedback retry; actual GPU attempts can therefore differ. Descriptor/program,
native-image and host target/index reads remain separate, just as they were
outside the old mirror counter. Initial metadata allocation is no longer counted
as guest bytes read. The final private log is
`/private/tmp/t5-bounded-mirror-private-final.log`.

All **13 r10 SPIR-V modules are byte-identical** to the committed timing round,
and validate for Vulkan 1.1. The audit still has 72 draws, seven shader pairs and
13 modules. Candidate exports are `/private/tmp/t5-bounded-mirror-spv`, matched
against `/private/tmp/t5-metal-stages-final`. This is a host refresh change;
pipeline keys, code generation and MoltenVK persistence policy are unchanged.
New GPU time, live throughput, frames and cache timings remain **OPEN** for the
supervisor. No GPU or console/S24 run was attempted here.

## Why this fits chapter 09 and ADR-010

Chapter 09 requires guest access through the process MAP table, exact fragmented
permissions, ordered writeback before releasing labels, and the existing
incremental bounded mirror. It does not require repeatedly loading unreachable
guest bytes. This change keeps that mirror and table layout, the existing
descriptor analysis, the same Backing boundary, the same Vulkan backend and
the same synchronous executor. It adds no process, thread, protocol, persistent
cache or build. Code/fetch/index/descriptor reads remain at their ordered use
point, root IB snapshots remain acquired before recycling labels, and every GPU
memory access retains its original checks. This is an internal optimization of
the documented mechanism, consistent with ADR-010's minimum of moving parts.

Proposed chapter-09 amendment for the supervisor (not edited here):

> Populate the MAP mirror only for a complete conservative read set proven from
> the admitted draw and its scalar descriptor construction. Unproven accesses
> refresh all readable MAPs, with a named counter. Check exact generations or
> freshly compare selected live pages before use; partial refresh never claims
> freshness for unselected pages. Preserve all feedback and completion ordering.

## Read-set proof and freshness

`buffer_ranges::analyze` extends the existing scalar-fact analysis. Buffer hints
remain acceleration hints checked by the GPU; a bounded read set additionally
requires coverage of **every** reachable memory access. Forward joins keep only
equal facts. Known fetch calls are analyzed with the caller's scalar facts;
relative registers, back edges, unresolved calls and bounded analysis exhaustion
require full refresh. Vector-to-scalar destinations invalidate scalar facts.
Unmodeled scalar construction stays unknown; it never becomes an invented zero.

The plan includes shader/fetch extents, all scalar load ranges (including nested
descriptor tables), full admitted T# surfaces including mip storage, and the
possible addresses of each V# operation. Flat V# bounds follow the exact scalar
offset/record limit. Indexed strided buffers include every accepted index and
typed component; address arithmetic remains modulo 2^32, with alignment/tail
coverage for physical word reads. An unbounded non-indexed vector offset or an
unhandled swizzle uses full refresh. Active index and colour/depth allocations
are conservatively included too. IBs and host-side resource reads still use the
existing MAP reader; this optimization does not cache or delay their acquisition.

The first audit fell back on 18/72 r10 draws because pointer construction lost
two facts: carry from `s_add_u32` into adjacent `s_addc_u32`, and a neighbouring
descriptor word incorrectly invalidated by MOVK. The analysis now propagates
that exact carry only across an adjacent known add/addc chain, discarding it on
any other instruction or CFG edge. MOVK uses the canonical opcode destination
width. Literal widening and GETPC follow the existing interpreter's rules.
All three private snapshots now have zero unproven read sets; the fallback
remains implemented and tested for other shaders.

The mirror lays out the same readable MAPs and byte-coverage masks without
eagerly reading their data. It refreshes only intersecting pieces, at most 16 KiB
each and split at MAP/backing boundaries. Exact generations avoid reading
unchanged tracked pieces. Untracked RAM uses the existing single volatile
cache-line comparison; equal bytes are not copied or uploaded. A hash would
still read those bytes and would either need exact confirmation or add collision
risk, so no probabilistic clean decision is introduced. Selected bytes are
checked every draw, including within a submit after an intermediate EOP.

Each piece records whether it has ever been loaded. A global revision certifies
**all** pieces only after a full refresh; a partial refresh cannot advance it.
This prevents both a newly selected page being mistaken for initialized zero
and an unselected modified page being forgotten by a later draw/full fallback.
MAP/ATTR/UNMAP changes rebuild layout/permissions, and the former launch-tail
invalidation stays intact. Backing replacement cannot reuse old generations.

Own target writeback, native-image invalidation, descriptor alias checks,
texture feedback, target replacement and observable sync retain their existing
flush/publish/retry boundaries. No new wait or early publication is added.
Every prepared heap update remains ordered with its draw; all guest writes
remain before their releasing label/interrupt. Full refresh is a normal path,
not a refusal or a manufactured memory error.

The draw-batch summary adds bounded/full refresh attempts, checked/changed
pieces and reused bytes to refreshed/uploaded bytes. Attempts include retries.
`phase=mirror` reports cumulative `wide_reasons_total` only when a full fallback
occurs. Reasons include scalar/buffer/image descriptors, scalar offsets,
unbounded vector offsets, swizzles, relative registers/loops, call/analysis
limits and address overflow. Existing r10/r11 GPU replays print per-submit deltas.

## Dirty tracking: later options, not implemented

This round needs no guest/QEMU changes. A later exact dirty feed could also
reduce reads of selected unchanged live pages, native textures and target
baselines. Absence of today's optional `DIRTY` message cannot certify freshness.
Any future capability needs a complete epoch contract, physical-alias coverage,
reset/replacement invalidation, and a full-refresh fallback on missing or
incomplete information. A useful first benchmark is the residual cost after
this bounded refresh is measured live.

**Guest pmap:** prefer existing FreeBSD mechanisms if a dirty feed is needed on
both VM and bare metal. `pmap_protect` operates on a specified pmap/VA range;
protecting only the compositor's mappings would miss a producer in another
process. A physical-page scheme can use the managed-page machinery around
`pmap_remove_write`, whose contract covers the page's mappings, but needs correct
busy/locking, write-fault rearming, COW/new-alias handling and separate treatment
of kernel/DMA writes. First-write traps and TLB shootdowns may cost more than
scanning these now-small active ranges. See the public
[pmap_protect manual](https://man.freebsd.org/cgi/man.cgi?apropos=0&manpath=FreeBSD+16.0-CURRENT&query=pmap_protect&sektion=9)
and [FreeBSD amd64 managed-page implementation](https://cgit.freebsd.org/src/tree/sys/amd64/amd64/pmap.c?id=280e50461a1f638088e7a0b9116976821c374b56).
This is a design evaluation, not a claim that protecting exported VM entries
alone is sufficient. No retail kernel was read or analyzed.

The preferred wire shape would reuse the existing graphics protocol's `DIRTY`
range message, with explicit negotiated completeness/epoch semantics. Track
physical exported pages across every process alias, aggregate to the runtime's
16 KiB pieces, and retain exact versions until every cache has consumed them.
Snapshot/rearm must not lose CPU writes around completion: do it before
releasing the producer, or use an atomic epoch handoff preserving concurrent
writes. Clearing/rearming after the guest has observed its label can recreate
the very stale-data failure this work avoids. Also invalidate on our own GPU
writeback. No new intermediary process or second message channel is justified.

**QEMU bitmap:** an alternative for the custom VM backend, conditional on
accelerator support and measured synchronization overhead. QEMU exposes dirty
snapshot/clear APIs parameterized by a client; its listeners synchronize the
accelerator first. A graphics consumer needs independent ownership/epochs so it
cannot clear migration/display consumers' state. That feed would need explicit
negotiation on the existing vhost connection, GPA/region identity, reset handling
and aggregation through the current MAP translation. HVF/TCG support for the
owner's exact QEMU build remains **OPEN**; do not infer CPU tracking from the
shared RAM mmap. See [QEMU memory dirty synchronization/snapshots](https://github.com/qemu/qemu/blob/master/system/memory.c#L1972).

Existing `VHOST_F_LOG_ALL`/`SET_LOG_BASE` describes logging **backend writes** for
migration, not delivering CPU-dirty pages to this backend. Its bitmap uses 4 KiB
guest-physical granules and atomic updates. An inverse CPU feed requires an
additional supported contract; simply enabling that bit does not implement it.
Our own writeback must still participate in invalidation. See
[the vhost-user migration logging specification](https://www.qemu.org/docs/master/interop/vhost-user.html#migration).
This option changes the custom QEMU/transport contract and has no bare-metal
equivalent, so it is a later measured choice under ADR-010, not part of this fix.

## Validation and commands

Default release runtime suite: **144 CPU tests passed** (50 library, five
display, 56 draw, 33 execution). New CPU regressions execute the independent
GCN interpreter across buffer addressing combinations and require every actual
accessible read to be covered or explicitly fall back; cover carry/MOVK,
fresh descriptor memory, newly selected/dirty/untracked pages and full fallback.
The isolated input fixtures validate both ordinary and diagnostic-array SPIR-V.
Private r10/r11 volatile comparisons, setup layout validation and vertex-memory
interpreter checks pass. All 13 r10 shader modules are unchanged/validated.

Two new ignored GPU tests are built but **not run here**. They require:

- Ordinary guest stores to an isolated vertex allocation and scalar constant,
  plus a texture in both software/hybrid modes, change the next submit's pixels
  through the same untracked backing, with no MAP/DIRTY/generation notification.
  Each submit still checks one executed draw, no skips/faults, label and interrupt.
- Unmodeled scalar descriptor construction performs a counted full refresh and
  produces the original triangle/pixels/completion, with no skip or fault.

CPU comparison (private paths are required, no GPU):

```sh
env RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --lib private_setup_read_sets_reduce_volatile_refresh_without_gpu \
  -- --ignored --nocapture
```

Supervisor GPU commands; first runs the new tests, second runs every public
draw GPU check, including the existing feedback, alias, resize, remap, faults,
depth, no-output and completion regressions:

```sh
env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws bounded_mirror_ -- --ignored --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws -- --ignored --skip private_ --test-threads=1 --nocapture

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R10_DIR=/private/tmp/t5-setup-r10-s24/runs/setup-r10/opgpu-ibs \
OPGPU_MAX_SUBMIT_COMPILE_US=2000000 \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r10_pipeline_cache_reuses_submit_564_and_completion_interrupt \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-bounded-mirror-r10-gpu.log 2>&1

env -u OPGPU_PIPELINE_CACHE_DIR RUSTC_WRAPPER= \
OPGPU_SETUP_R11_DIR=/private/tmp/t5-setup-r11-s24/runs/setup-r11/opgpu-ibs \
cargo test --offline --release --manifest-path graphics/runtime/Cargo.toml \
  --test draws private_setup_r11_gpu_predecessors_complete_before_damaged_submit_534 \
  -- --ignored --exact --test-threads=1 --nocapture \
  > /private/tmp/t5-bounded-mirror-r11-gpu.log 2>&1
```

The r21 follow-up makes the r10 gate explicitly warm: the first replay reports
initial compilation, the second creates a fresh device and must meet the same
two-second threshold, and a third reuses that device with zero creations. Cold
cost remains reported; an all-hit application cache cannot satisfy the warm
compilation measurement. No runtime persistent MoltenVK cache is enabled.
Existing r9 completion and setup/text
private GPU commands remain in `t5-hybrid-textures.md`.

After GPU checks, S24 can reuse both unchanged r9 kernel modules:

```sh
env RUSTC_WRAPPER= cargo build --offline --release \
  --manifest-path graphics/runtime/Cargo.toml --bin opgpu

env -u OPGPU_PIPELINE_CACHE_DIR MAKEOBJDIRPREFIX=/private/tmp/t5-setup-r21-obj \
python3 tests/orbis/syscore_explore.py --private-lock --out /private/tmp/t5-setup-r21-s24 run \
  --image /Volumes/Dane/orbkit-dev/obj/s24/image/openprospero.qcow2 \
  --retail-dir /Volumes/Dane/orbkit-dev/obj/s24/image/retail \
  --label setup-r21 --wait 600 \
  --module /private/tmp/t5-setup-r9-build/orbis.ko \
  --opgpu-module /private/tmp/t5-setup-r9-build/opgpu.ko \
  --opgpu-backend "$PWD/graphics/runtime/target/release/opgpu" \
  --opgpu-draws --opgpu-frames /private/tmp/t5-setup-r21-s24/frames \
  --opgpu-capture-draw-class textures --opgpu-capture-after-submit 0 \
  --opgpu-capture-admission-tails
```

Measure submit throughput/execute time, the refreshed/uploaded/reused byte
deltas, bounded/full attempt counts and fallback histogram, existing fence and
compiler timings, and end-of-run frames/page/text/background quality. Admission
tails remain enabled to diagnose any renewed IB-reuse symptom. Keep all logs,
captures and frames private. No commit, push, bead close or console run is made
by this worker. Beads remains unavailable (`openat LOCK: operation not permitted`).
