# T5: where a Celeste title frame spends its time (op-xe1.28)

2026-11-04. Celeste (CUSA11302, the owner's dump) renders its title screen in draw mode
(op-xe1.25), at about 0.4 fps on the Legion. This note records where the frame goes, the
plan to cut it and what not to do. Chapter 09 holds the rules; this note holds the evidence.
Labels: MEASURED, READ (`file:line` at main 58feb07c), ASSUMED.

Runs (private captures, owner's dump): Legion KVM with the AMD Phoenix iGPU under Mesa RADV —
`cdraw8` (f4462d7d), `cbase1` (f4462d7d) and `csnoop1` (snooped buffers, 58feb07c); Mac
MoltenVK — `cmac13` (1092 Celeste frames, only 3 draws per frame admitted then).

## 1. What a frame costs (MEASURED)

One Celeste frame is one submit on ctx 3 with 22 draws (18 render passes, 7 vertex prepasses,
29 command buffers, 29 fence waits, 19-21 sync points), plus an empty submit. Means over 30
frames, `phase=draw_batch ctx=3`:

| | f4462d7d | 58feb07c (snooped buffers) |
|---|---|---|
| execute | 2391 ms | 1669 ms |
| readback | 568 ms | 69 ms |
| refresh | 439 ms | 407 ms |
| staging | 369 ms | 389 ms |
| GPU queue idle | 1533 ms | 870 ms |
| mirror refreshed bytes | 521 MB | 522 MB |

Per Celeste frame the ShellUI compositor (ctx 2) runs three submits of five draws each, with as
many sync points as draws, for **about 660 ms** on the same single worker (`csnoop1`, five
frames 652-674 ms). The wall-clock frame is therefore about 2.3 s, not 1.67 s.

Packets per Celeste frame (`csnoop1`, ctx 3, 126 frames): about 20 `DMA_DATA`, 5 `ACQUIRE_MEM`,
17 draws and one each of `WRITE_DATA`, `WAIT_REG_MEM`, `EVENT_WRITE` and `EVENT_WRITE_EOP`; no
CE counter packets. `cmac13` on the Mac shows the same shape (23.6 `DMA_DATA`, 5.6
`ACQUIRE_MEM`). Every Celeste `DMA_DATA` is the `CP_DMA_READ_TAGS` prefetch form
(`t5-ce-packets.md`).

## 2. Causes

1. **Prefetches end draw batches.** The executor flushes queued draws for every `DMA_DATA`
   before it classifies the form (READ executor.rs:869 sets `read_tags`, :888 flushes, :921 skips
   the store). Each of the ~20 prefetches per frame becomes a sync point: readback, CPU merge,
   store and a later reload of the target.
2. **One mirror for all contexts.** The draw engine keeps one `Option<Mirror>` (READ draw.rs:95);
   a context switch rebuilds it without inheriting residents (mirror.rs:318-326) and uploads the
   whole mirror (draw.rs:1989-1991). MEASURED `csnoop1`: every Celeste submit enters 59,979 pages
   and leaves 2,042; the next compositor submit enters 2,042 and leaves 59,979. `cmac13`: the
   rebuild is 62-64 ms of an 83-89 ms Celeste submit on the Mac.
3. **Resident targets are re-read before every draw.** On live RAM the backing has no revision
   (READ vhost.rs:28-106), so each continuing resident colour/depth/stencil target is read in full
   to detect CPU writes (draw.rs:1597-1661), about 18.7 MB per draw (ASSUMED from 168 MB written
   per frame).
4. **Attachments are mirror payload.** `read_set` adds the full colour and depth targets to every
   draw (draw.rs:2367-2387, SPEC.md:373), although the GPU reads them through Vulkan images; the
   backend's own publication writes are then found "changed" and re-uploaded.
5. **Per-batch allocations.** Staging, status, readback and linear buffers are created per batch
   (batch.rs:876-1022), and D32/S8 planes are tiled on the CPU (GPU tiling covers D16 only,
   draw.rs:3297).
6. **The compositor** draws one draw per sync point (MEASURED `sync_points == draws` on ctx 2);
   its reasons are not logged yet.

## 3. Plan (one bead each, children of op-xe1.28)

Measurement first, then the steps in order; each step is judged on 30-frame means on the Legion
and replay hashes at every label, one VM or gate at a time.

- **M1 — sync and batch-shape counters, no behaviour change.** Per-submit `sync_reasons`
  (by flush reason), `clean_drops`, `immediate_draws`, `reloads_same_surface`; executor DMA forms
  (`dma_read_tags`, `dma_memory`, `dma_fill`, `dma_zero`); the existing `batches`,
  `queued_draws`, `staged_bytes`, `feedback_retries`, `target_loads`, `target_readbacks`; and
  `buffer_allocs`/`buffer_alloc_us`.
- **M2 — mirror counters, no behaviour change.** Rebuild reasons (`missing`, `ctx`, `maps`,
  `layout`), `refresh_us` split into mirror, target check, target load, publication read,
  texture refresh and stencil reads; `read_set_attachment_bytes`; changed pieces split into
  entering and revalidated.
- **Step 1 — a `CP_DMA_READ_TAGS` prefetch no longer ends the draw batch.** The source is still
  read and checked through MAP; a source fault still resolves queued draws first; copies, fills
  and the zero-byte form keep their flush. Expected 200-480 ms on the Legion, 37-64 ms on the Mac
  (ASSUMED). No chapter 09 rule changes: it applies the batching rule of op-xe1.12/13.
- **Step 2 — resident targets are not re-read before each draw (owner decision).** Guest CPU
  writes reach a resident target only through an ordering point that already ends residency
  (submit start/end, `WAIT_REG_MEM`, labels, EOP, CP stores); a CPU write racing queued draws is
  kept by the CPU-wins merge at publication. Expected 30-85 ms on the Legion, about 0 on the Mac
  (ASSUMED).
- **Step 3a — one draw mirror per context** (the two most recent drawing contexts; MAP
  changes rebuild with inherited residents while the shared import layout matches, and a layout
  change rebuilds without inheritance as before; destroy or a confirmed revoke drops the entry).
  Host mirrors only: a switch still uploads the selected mirror into the one shared device heap
  (step 3b). Expected 70-115 ms on the Legion, 47-62 ms on the Mac (ASSUMED). Merged 2026-11-05
  (bb33e815); live proof pending.
- **Step 3b — a deferred heap per retained context (owner decision: 2 x 336 MiB).** Removes the
  whole-mirror re-upload on a switch, about 260 MB per frame on the Legion (80-130 ms, ASSUMED).
- **Step 4 — colour and depth attachments leave the mirror read set** (gated by M2
  `read_set_attachment_bytes`); shader reads of attachment memory enter through a proven T# or V#
  or make the draw wide. Expected 73-135 ms on the Legion (ASSUMED).
- **Step 5 — reuse transfer buffers, command pools and fences** (gated by M1 `buffer_alloc_us`).
- **Step 6 — GPU tiling for `Z_32_FLOAT` and `STENCIL_8`** (gated by M1 and the tiling share).
- **Step 7 — the mirror survives refusals and the software-texture fallback** (only if M2 shows
  `mirror_rebuild_missing > 0`): capability checks move above `Mirror::refresh_cached`.
- **Step 8 — the compositor's one-draw-per-sync-point submits**, opened with M1's ctx 2 reasons;
  about 660 ms per Celeste frame on the Legion (MEASURED), probably the largest remaining lever.

Expected after steps 1-6 (ASSUMED): Legion from 1.67 s to about 0.6-1.15 s for ctx 3; Mac about
90-130 ms less per Celeste frame. Neither reaches 33 ms; what remains is per-draw preparation,
CPU publication at release points on RADV, and the compositor.

## 4. What not to do

- Do not relax the CE/DE, `DUMP_CONST_RAM`/`LOAD_CONST_RAM` flushes or the fault-prefix rule:
  Celeste's frame has none of those packets.
- Do not add per-pending hazard ranges, asynchronous submit tickets or early kick: no CP stores in
  the stream, the GPU is busy only about 255 of 1669 ms, and overlap was measured and dropped
  (chapter 09, op-xe1.13).
- Do not relax `ACQUIRE_MEM`, `SURFACE_SYNC` or EOP-without-data alone: those sync points move to
  feedback with no net gain.
- Do not build lazy publication (retained-target table, GPU forwarding, cross-submit residency)
  before steps 1-6 and M1's reasons say it is needed.
- Do not enable host import on RADV without a probe and an amendment (op-xe1.27 found zeros in
  non-snooped GTT).
- Do not add a DIRTY feed, hashing or a fence-inferred epoch to the mirror (SPEC.md:388-393).
- Do not read `mirror_copied_payload_bytes` as traffic: it is a gauge (vhost.rs:509).

## 5. Results

Filled per step at merge (Legion 30-frame means, Mac S24).
