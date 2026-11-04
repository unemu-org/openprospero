# S33: can the opgpu draw path reach 30 fps for Celeste? (op-1y2.1)

2026-11-04. Revised experiment plan for spike S33 under target T8 (`op-1y2`). This note also holds
the result once the spike is done. Prototype code stays on `spike/s33-gpu-resident`. Only this note,
the chapter 09 or ADR change and any console experiments merge.

Labels: **MEASURED** names a run or log. **READ** is `file:line` at main 32919bee (the spike base
faa735ec adds only documents); FreeBSD citations are at the pinned stable/15 tree 03d26200a59.
**ASSUMED** is not established. Runs are private (the owner's Celeste dump CUSA11302) and are
referenced only by label: Legion `csnoop1`, `cfcA1`, `cfcB1`, `cnd1`; Mac `cmac13`. Captures, frames
and logs stay on Dane and the Legion and are never copied into git.

## 1. Question and status

**Question** (bead op-1y2.1): with its guest-memory mirror and CPU publication at every sync point,
can the opgpu draw path reach 33 ms per Celeste frame (title plus compositor) on the Legion? Or does
it need render targets that stay GPU-resident and reach guest memory only at points the guest can
observe?

**Hypotheses.**
- (a) After the cheap steps, the current design stays an order of magnitude above 33 ms.
- (b) Publishing only at observation points brings the frame to tens of milliseconds, with GPU
  time as the floor.

**Status.** The plan has been revised after a design critique of 16 numbered problems (section 10)
and the owner's decision to add arm Cs, C with sensors (section 3.5; section 10, owner additions).
The spike ended on day 2 under stop rule 1 (owner verdict 2026-11-04: publication alone is not the
floor); see Results. The time box was 5 working days; the steps and their hours are in section 8.

**Scope limit.** The replay covers Celeste's **title screen only**. A gameplay window follows once
host input exists (T8). Generalising to other titles stays ASSUMED and goes in the risk map.

## 2. Facts that shape the experiment

1. **Every flush publishes everything and ends residency.**
   - READ: the comment at draw.rs:527-529 says so. The code takes the resident target at
     draw.rs:556, publishes or stores depth at draw.rs:693-733 and publishes colour at
     draw.rs:748 (`publish_target`, draw.rs:797).
   - READ: every submit ends with a `submit_completion` flush (executor.rs:341, 346) before
     `SubmitComplete` (executor.rs:356). A submit error also publishes the completed prefix
     (executor.rs:362-370).
   - READ: only the read-only depth handoff keeps a plane past a flush (`held_depth`,
     draw.rs:701-716).
2. **Sync points are not the dominant cost** (MEASURED `cfcA1`/`cfcB1`, 30 ctx 3 frames each,
   bead notes).
   - Main as of 32919bee (`cfcB1`, READ_TAGS merged): execute 1600 ms per frame and 15 sync points
     `{acquire_mem 4, host_read_alias 5, attachment_switch 2, htile_visibility 2,
     depth_switch_or_cpu_change 1, eop_label 1}`. The compositor took 719 ms per Celeste frame.
   - The `cfcA1` split: `mirror_refresh_us` 328 ms, `texture_refresh_us` 101 ms, staging 415 ms
     and queue idle 841 ms. The read set was 521 MB, of which 273 MB were attachments.
   - Removing 11 `dma_data` flushes saved 6% and exposed `attachment_switch`, `htile_visibility`
     and `depth_switch_or_cpu_change`, so removing one flush reason exposes the next.
3. **Only two points per Celeste frame let anything but the GPU see target bytes** (MEASURED
   `csnoop1`, 126 frames; READ code):
   - the flip of the VideoOut buffer Celeste rendered into. The host presenter reads guest RAM
     after `FlipDone` (vhost.rs:613-621).
   - Celeste's CPU after the frame-end EOP interrupt. Whether it reads target pages is unknown (U1).

   Every other per-frame packet is GPU-internal or touches labels only. The about 20 `DMA_DATA`
   READ_TAGS per frame are shader-code prefetches whose bytes are discarded. They no longer flush
   (executor.rs:873, 904-905).
4. **Celeste renders straight into its two registered VideoOut buffers** (8,355,840 B each). Each
   has its own Z32F, S8 and HTILE plane, and each frame starts with an HTILE depth/stencil clear
   (MEASURED early frames).
   - READ: HTILE draws are immediate (`defer = batching && htile_layout.is_none()`, draw.rs:1568)
     and flush with `htile_visibility` (draw.rs:1355-1360).
5. **The compositor (ctx 2) samples nothing while Celeste runs.**
   - MEASURED `csnoop1`: no texture counter moves across 489 ctx 2 submits. Its publications are
     all unchanged (`target_written_bytes=0`).
   - Its cost is the context-switch mirror rebuild (486-544 ms for the first ctx 2 submit after
     ctx 3) plus one sync point per draw.
   - It is not constant per Celeste frame: from `cfcA1` to `cfcB1` it went from 600 to 719 ms.
6. **The flip path.**
   - READ: the kernel never reads pixels. `FLIP` is accepted only after `SUBMIT_COMPLETE`
     (display.rs:202-208).
   - READ: a vsync flip (mode ≠ 3) sleeps on the single queue worker (display.rs:209-222,
     clock.rs:14-26). This sleep has never been measured.
7. **The 5 `host_read_alias` flushes per frame are probably false positives** (ASSUMED until
   `OPGPU_PROFILE_SYNC` shows reason plus colour base).
   - READ: the check uses a fixed 16 KiB window from every shader address and from every
     pointer-like SGPR pair (draw.rs:364-378).
   - MEASURED: decoding the `csnoop1` faults 01/03/05 shows that Celeste's PS/VS programs and an
     index buffer end within 16 KiB below each VideoOut buffer.
8. **Every draw reads its attachments through the mirror and re-reads resident targets.**
   - READ: colour and depth ranges are in every draw's read set (draw.rs:2431-2452).
   - READ: on live RAM a resident target is re-read in full before each draw. Colour is re-read at
     draw.rs:1622-1642, depth and stencil at draw.rs:1645-1697.
   - Consequence: any design that keeps targets unpublished in the GPU, but leaves this path as it
     is, publishes them again on every draw.
9. **The capture cannot record Celeste today.**
   - READ: a window starts at the first drawing submit from *any* context (capture.rs:182). It
     aborts on another context or an ID gap (capture.rs:184-193).
   - READ: a snapshot refuses more than 256 MiB of MAPs or more than 65536 MAPs
     (capture.rs:865-870). It is built fully in memory, encoded into a second copy and held until
     after execution (capture.rs:194-211, 215-246).
   - READ: the decoder refuses dumps above 272 MiB (dump.rs:10, 81-84).
   - READ: Celeste maps about 3 GiB of GPU-visible memory (09-graphics.md:453). How many MAP
     entries that is after merging is unknown.
   - READ: the replay reader holds about three copies of file 0: the whole-file read and decode
     (sequence_bench.rs:102-110) and the clone in `initialize` (sequence_bench.rs:192).
10. **The replay has five properties the plan must work around** (READ):
    - It replays one context and never switches.
    - `reconcile` writes every differing 4 KiB run of the next admission snapshot, so it cannot
      tell CPU writes from GPU output (sequence_bench.rs:219-255).
    - It asserts `queued_draws == executed_draws` (sequence_bench.rs:456-460). Immediate draws are
      counted separately (draw.rs:2303-2305; vulkan lib.rs:873).
    - Snapshots carry no REGISTER or FLIP (capture.rs:849-981).
    - The replay clock is constant (sequence_bench.rs:11-16), so a vsync FLIP would fail with
      "display clock did not advance" (clock.rs:23).
11. **Every Vulkan submission waits on its fence** (vulkan lib.rs:1385-1410), each `commands()`
    call included (lib.rs:1413-1447). GPU timestamps cover only draw batches (batch.rs:1112-1125).
    Overlap was dropped earlier because "every batch boundary of the setup page is a sync point"
    (09-graphics.md:394-395). A retaining design removes exactly that premise.
12. **The rules today.**
    - SPEC.md:236-243: publication "does not assume the CPU cannot read a target after a label".
    - 09-graphics.md:309-311: write-back is required before any label, EOP, flip or other point
      the guest can observe.
    - 09-graphics.md:239-243: GPU results return to process memory at the fence.
    - SPEC.md:388-393: per-piece freshness has no inferred clean epoch. `DIRTY` (0x23) is reserved
      (SPEC.md:100, 486-487).
13. **FreeBSD facts for the U1 probe** (READ pinned tree):
    - Direct memory is an `OBJT_PHYS` object (sce_dmem.c:1178), and such objects are unmanaged
      (vm_object.c:417-418).
    - `vm_fault_populate` maps a whole run of pages with `pmap_enter` (vm_fault.c:642-700), and
      `pmap_enter` sets `PG_A` on every PTE it writes (pmap.c:7148).
    - Prefault maps up to 4 neighbours on each side without `PG_A` (vm_fault.c:112-113, 449;
      `pmap_enter_quick_locked`, pmap.c:7713).
    - So a fault does not identify the page that was touched, in either direction. A `sv_trap`
      fault probe would be wrong; it was the original design (`sv_trap` at trap.c:473-474).
    - The populate run is the phys pager's cluster: 1024 pages (4 MiB) by default, set by the
      read/write tunable `vm.phys_pager_cluster` (phys_pager.c:214-218). Populate rounds the
      faulting index down to that cluster (phys_pager.c:240-248), and its loop calls `pmap_enter`
      for every page of the cluster inside the faulting map entry, with the fault's access type
      (vm_fault.c:642-700). Each such PTE gets `PG_A`, plus `PG_M` on a write fault
      (pmap.c:7148-7150), whether or not that page was touched.
    - A page that is already resident takes the soft fast path instead. It maps only the faulting
      page through `pmap_enter` and prefaults neighbours without `PG_A` (vm_fault.c:440-449).
      Populate runs only from the allocation path (`vm_fault_allocate`, vm_fault.c:1301,
      1318-1321), that is, when the faulting page is not resident. Such a fault still enters
      every *absent* PTE of its cluster with `PG_A`, resident pages included. A present PTE that
      differs only in `PG_A`/`PG_M` is left as it is (pmap.c:7264-7265, 7368), so populate never
      re-marks a PTE whose bits a scan has cleared.
    - `gc_pin` removes the user PTEs of every newly exported range that the GPU or the CPU can
      write (gc_exec.c:326). The VideoOut targets are such ranges, so their PTEs are absent right
      before the first submit that exports them.
    - The per-page referenced/modify helpers `pmap_is_modified`, `pmap_ts_referenced` and
      `pmap_clear_modify` assert that the page is managed (KASSERT on `VPO_UNMANAGED`,
      pmap.c:8789, 8966, 9310). `pmap_advise` skips unmanaged mappings (pmap.c:9212, 9256). None
      of them can be used on direct memory.
    - `pmap_pte` is static (pmap.c:1577), while `pmap_invalidate_range` is exported
      (pmap.c:3362).
    - `vm.pmap.pg_ps_enabled` is a loader tunable (pmap.c:423-425).
14. **The guest side is not the limit** (MEASURED `cnd1`, main 32919bee plus the counters backend,
    `--opgpu-no-draw`, bead notes).
    - In about 360 s of backend life there were 40,465 submits. The presenter showed Celeste
      (ctx 3, port 0) for 251 s and reported `dropped=13432` flips.
    - That is about 50 flips per second, with an upper bound of 54. It is ASSUMED that most of
      the dropped flips are ctx 3; if part of the count is ShellUI before the title, the rate is
      lower.
    - Reading: with draws skipped, the guest CPU, kernel export and transport let Celeste flip
      about every 20 ms on the Legion. The draw path is the whole gap to 33 ms.
    - What `cnd1` lacks: there are no per-flip or per-context timestamps, no `flip_us`, and no
      count of ctx 2 submits per Celeste flip. The flip rate is inferred from the presenter's drop
      counter. The no-draw rerun `s33nd1` (section 6) measures these.

## 3. Arms

The arms are **cumulative**: main ⊂ A ⊂ Bs ⊂ Bl, and C ⊇ A. C-async adds overlap on top of C. Cs
(owner decision) is C-async plus two sensors fed by our kernel (section 3.5). One binary serves
every arm, selected by `OPGPU_S33_VARIANT=main|A|Bs|Bl|C|Casync|Cs`. The variable is read beside
`OPGPU_PROFILE_SYNC`: in vhost.rs:326-330 for live runs and in sequence_bench.rs:298-304 for the
replay.

The replay keeps the DrawEngine across windows (sequence_bench.rs:317-347, 535). Retained state is
therefore cleared at the start of each window; otherwise B and C would read stale images.

| Arm | Definition | Code points | Gives up | Proof counters (per frame) |
|---|---|---|---|---|
| main | 32919bee unchanged | none | nothing | `cfcB1` shape: 15 sync points with the reasons in fact 2 |
| A | main + A2 + A3 + A4 | see 3.1 | see 3.1 | `host_read_alias=0`; `target_check_us` only at first use per submit; `mirror_refreshed_bytes` falls by about `read_set_attachment_bytes`; **`fence_waits`, `command_buffers`, `batches` fall** (not just the reasons) |
| Bs | A + retained table, HTILE on the GPU included; publish at observation points only | 3.2 | guest RAM is stale between GPU-internal sync points inside a submit | `publications{T1..T14}`, `published_bytes{trigger}`, `deferred_publications{reason}`, `retained_hits` against guest `target_loads`; **T10 publications from attachments ≈ 0**; `immediate_draws=0` |
| Bl | Bs + retention across labels, EOP and submit end; publish at flip and overlaps | 3.2 | CPU reads after a label or EOP see stale bytes unless U1 is clean (R1) or a kernel trigger exists | `published_bytes` ≈ one VideoOut plane per flip plus overlaps; `flip_publications` = flips; T1 publications = 0 |
| C | A + the same table; publish only at flip (T12) and fault (T3); HTILE on the GPU | 3.3 | all publication except flip; measurement only | `stale_samples{T#,V#,mirror,CP}`; `immediate_draws=0` |
| C-async | C + no fence wait at GPU-internal sync points | 3.3 | fault-prefix granularity at deferred points; measurement only | `fence_waits` ≈ labels + flips + 1; `queue_idle_us` |
| Cs | C-async + read and write sensors from the kernel's page-table walker | 3.5 | the first CPU read of each observed entry is stale; writers that set no page-table bit; `DIRTY` used as a freshness signal (spike only) | `sensor_scan_us`, `dirty_pages`, `sensor_publications`; check mode: `sensor_missed_pieces` = 0 against the byte compare; C's `stale_samples` |

Arm S (the context-switch steps 3a and 3b) is **not built for the VM arms**. The replay never
switches context, and the switch cost comes from counters (ASSUMED additive). S is built only if
the verdict depends on it (stop rule 6).

Bl is **always measured**. It is a measurement-only arm when U1 does not admit it, and it still
supplies the number that option (iv) in section 9 needs.

### 3.1 A: the cheap steps

- **A2, exact host-read extent.** In draw.rs:364-378, replace the fixed 16384-byte windows with the
  `read_program` extent (draw.rs:3585) and with proven user-pointer extents. Nothing is given up.
- **A3, no resident re-read inside a submit** (step 2, owner decision). Skip the colour check at
  draw.rs:1622-1642 and the depth/stencil check at draw.rs:1645-1697 after the first use of a
  target within a submit.
  - Given up: a CPU write that races queued draws inside one submit. The CPU-wins merge at
    publication keeps it (`t5-frame-cost.md` §3, step 2).
- **A4, attachments leave the read set** (step 4). In draw.rs:2431-2452, keep the `attachments`
  counter and drop the `reads.add` for attachment ranges.
  - Given up: shader reads of attachment memory must arrive through a proven T# or V#. The existing
    feedback aliases cover that (draw.rs:1431-1438, 1824); otherwise the draw becomes wide.
- READ_TAGS (A1) is already in main.

### 3.2 B: retained targets published at observation points

**Table.** `retained` sits beside `resident` and `depth_resident` (draw.rs:93, 110-112).
- Key: physical spans (backing id and offset) from `Mappings::read_segments` (memory.rs:128). This
  follows the native-texture precedent and catches aliases across contexts and remaps.
- Each entry holds:
  - ctx, the resolved surface, `comp_swap` and kind (colour, depth, stencil or HTILE);
  - the GPU result holding the **tiled bytes publication would write**;
  - the guest baseline: the bytes last loaded or published, used for the CPU-wins merge;
  - aliases, a dirty flag, the producing submit and an LRU stamp.
- Budget: 512 MiB, LRU.

**Code points.**
- **Flush.** In `flush_inner` (draw.rs:520-795), a policy keyed by `(reason, entry)` replaces the
  unconditional colour publication (draw.rs:748) and the depth store (draw.rs:716-733). The batch
  still ends, and the fence, the per-draw status check and valid-prefix recovery stay. Only the
  guest write is deferred.
- **LOAD.** In draw.rs:1924-2000, a retained hit uses `SurfaceSource::Retained`
  (guest_surface.rs:11-14, 110, 134; the depth handoff already uses it, draw.rs:1739). It skips the
  guest read at draw.rs:1944, except for the guest-baseline compare once per entry per submit
  (T16).
- **Alias consumers** must see every dirty retained entry, not only `resident`:
  - `needs_host_read` (draw.rs:350-363);
  - the texture-discovery aliases (draw.rs:1431-1438);
  - the read-set and feedback aliases (draw.rs:1790-1806, 1824).

**Triggers** (Bs, then where Bl and C differ):

| # | Observation point | Code point (READ) | Bs | Bl | C |
|---|---|---|---|---|---|
| T1 | label: `WRITE_DATA`, `RELEASE_MEM`, EOP with data | executor.rs:835, 1299 | publish all dirty of ctx | publish nothing (rule R1); Probe A decides afterwards whether Bl is admissible | none |
| T2 | submit end | executor.rs:341, 346 | publish all of ctx | retain | retain |
| T3 | fault or error: `packet_fault`, `renderer_dependency` (the error path), `recovery_suffix` | executor.rs:362-370, 705; draw.rs:449, 790 | valid prefix, as today | same | same |
| T4 | IB fetch overlaps | executor.rs:627-636 | publish overlapping | same | stale (counted) |
| T5 | `WAIT_REG_MEM` address overlaps | executor.rs:1354 | publish overlapping | same | stale |
| T6 | `DMA_DATA` memory forms; `LOAD_CONST_RAM` source; `DUMP_CONST_RAM` destination | executor.rs:904-905, 1132, 1176 | publish overlapping; a destination also drops the entry | same | stale |
| T7 | label destination inside a retained range | executor.rs:836 | publish, then drop | same | drop |
| T8 | shader code, user pointer or index overlaps (exact extents from A2) | draw.rs:364-378, 1242 | publish overlapping | same | stale |
| T9 | T# of a retained target | textures.rs:173, 235 → draw.rs:996 | publish; forwarding only if U2 requires it | same | stale (counted) |
| T10 | V# or mirror page read of a retained range | draw.rs:1824, 1831 | publish | same | stale |
| T11 | DB reads a retained colour range or the reverse (`depth_colour_alias`); an HTILE draw whose depth, stencil or HTILE plane cannot be served from the table (`htile_visibility`) | draw.rs:1400, 1359 | publish overlapping | same | stale |
| T12 | flip of a registration that overlaps an entry | display.rs:258, before `FlipDone` | already published | publish that entry | publish |
| T13 | UNMAP, ATTR, UNREGISTER, CONTEXT_DESTROY | dump.rs:306-310, 323-334, 350-356 | publish while still mapped, then drop; destroy only drops | same | drop |
| T14 | budget eviction | new | publish, then drop | same | drop |
| T15 | guest CPU reads an unpublished page | none | covered by T1 and T2 | R1 if Probe A is clean, otherwise option (iv) | none |
| T16 | guest CPU writes into a retained range: `cpu_colour_change`, and the CPU-change half of `depth_switch_or_cpu_change` | draw.rs:1622-1697 today (flushes at 1639, 1696) | compare with the baseline at first use per submit; CPU-wins merge into that entry, publish it, reload | same | ignored |

These sync points still end a batch but **stop publishing** in B and C:
- `acquire_mem`, `surface_sync`, `pfp_sync_me` (executor.rs:1344-1351);
- `eop_without_label` (1294), `wait_on_ce_counter` (1218), `increment_de_counter` (1202),
  `pipeline_stats_control` (1105);
- `attachment_switch` (draw.rs:1621), the switch half of `depth_switch_or_cpu_change` (1696),
  `resource_budget` (1213).

**HTILE.** HTILE is a retained plane kind next to colour, depth and stencil. The HTILE-on-GPU change
built for C on day 2 lives in the table, so Bs and Bl get it too.
- `defer` no longer depends on `htile_layout` (draw.rs:1568). An HTILE draw loads its depth, stencil
  and HTILE planes from retained entries when the view matches, and otherwise from guest memory as
  today. `htile_visibility` (draw.rs:1359) then ends a batch only for T11.
- Today an immediate HTILE draw stores its depth, stencil and expanded HTILE planes at the draw
  (draw.rs:2332-2340; HTILE at 3550-3551). In Bs, Bl and C these planes are retained and are
  published by the trigger table.
- So `immediate_draws` = 0 in Bs, Bl and C, and Bs − C, Bl − C and stop rule 3 compare publication
  policies only. A keeps immediate HTILE draws like main and reports `immediate_us` and
  `immediate_store_us` (Brief 1).
- If HTILE on the GPU does not work by the end of day 2, Bs, Bl and C keep immediate HTILE draws.
  Their `immediate_us` and `immediate_store_us` are then subtracted from each of them before
  bound(C-async), Bs − C, Bl − C and stop rule 3 are computed. The result states which of the two
  was done.

With T3, T11, T16 and these lists, every flush reason in the code has a B and C policy: the
`flush_for` and `flush_mode` reasons in draw.rs, and the `flush_draws` and `barrier` reasons in
executor.rs.

The compositor ends every draw at a label (fact 5; U4 confirms the reason), so under Bs it publishes
once per draw. That cost belongs to Bs and is counted (critique 8).

### 3.3 C and C-async: upper bounds

- **C** keeps the B table with a different policy:
  - only T12 and T3 publish;
  - T4-T11 read stale bytes and count `stale_samples`, so zero means C was in fact correct for the
    window;
  - T16 is ignored and T13 drops the entry;
  - HTILE draws defer and keep their metadata on the GPU, so the per-frame HTILE clear is no longer
    immediate.

  Stale T# reads stand in for forwarding: the native cache sees unchanged guest bytes, so no
  forwarding code is needed.
- **C-async** removes the serial wait that C keeps. At GPU-internal sync points it records a barrier
  in the same command buffer, or submits without waiting. It waits only at T1, T2, T3 and T12, and
  checks draw statuses at the next real wait. The code point is `submit_and_wait`
  (vulkan lib.rs:1385-1410).
- **Fallback.** If the table does not replay a window correctly by midday of day 2, the worker
  builds **C-lite** and C-lite-async instead (about 2 h): skip publication but keep the guest LOAD.
  - C-lite overstates the cost by `target_load_read_us` plus the LOAD staging (overstatement O).
  - Stop rule 1 (section 7) is then read on C-lite-async. If its bound is 33 ms or less, rule 1
    does not fire. If the bound minus O is still above 33 ms, rule 1 fires. Both readings go
    through the same day-3 confirmation as the full table.
  - Between those two, rule 1 waits for the full table, which must then replay by midday of day 3.
    If it does not, Bs and Bl cannot be built and are listed as unmeasured (stop rule 7).

### 3.4 The freshness axis (replay only)

- **F0** is untracked RAM, as in live runs.
- **F1** is `OPGPU_SEQUENCE_TRACKED=1`, which gives exact page generations to the mirror and to
  native textures. It is the upper bound for any kernel DIRTY feed.
  - F1 assumes that **no CPU write lands in GPU-read pages while a submit executes**. Live, the
    per-draw compare covers such writes (SPEC.md:388-393). Probe A's dirty bits in the execution
    interval measure whether this happens (section 5).
- F1 cannot be combined with shared RAM (sequence_bench.rs:338-341). On the Legion, run F0 and F1
  unshared, plus one F0 shared run as a parity check. On the Mac, run shared only.

### 3.5 Cs: C-async plus sensors (owner decision 2026-11-04)

**Definition** (bead op-1y2.1 notes). Cs prices "fast by default with safety nets" next to B (full
correctness) and C (no publication). It is C-async (publication only at T12 and T3, no fence wait
where nothing observes) plus two sensors fed by our kernel:
- **Read sensor.** A guest CPU access to a page of a retained colour, depth, stencil or HTILE entry
  that holds unpublished GPU output marks the entry *observed*, and the event is counted. From the
  next submit, an observed entry is published as in Bs (T1 and T2).
- **Write sensor.** Guest CPU writes to GPU-visible pages come from modified bits. Only pages
  reported modified are refreshed and uploaded; the rest skip the byte compare. The same report
  drives T16: a CPU-wins merge into the entry, as in Bs.
- T4-T11 stay as in C: stale and counted. The sensors cover CPU observers only, so Cs is correct
  for a window only when `stale_samples` = 0 there, as for C.

**The preferred mechanism fails on direct memory** (READ). The supervisor proposed the per-page
pmap API across all mappings of a page, called from the gc export path: `pmap_is_modified` and
`pmap_clear_modify` for writes, and `pmap_ts_referenced` for reads.
- The place allows it. The submit ioctl runs in the submitting thread, which may sleep, and every
  export already holds its pages (`r->pages`, gc_exec.c:317-318).
- The pages do not. Direct memory is `OBJT_PHYS` (sce_dmem.c:1178), hence `OBJ_UNMANAGED`
  (vm_object.c:417-418). `pmap_enter` puts only managed mappings on the pv list, and it sets
  `PGA_WRITEABLE` only for them (pmap.c:7327-7337). The helpers find mappings through that list.
- Our kernel includes GENERIC (kernel/conf/OPENPROSPERO:12). Stable/15 GENERIC has no
  `INVARIANTS`, which only sys/conf/std.debug:10 sets. So the `VPO_UNMANAGED` KASSERTs
  (pmap.c:8789, 8966, 9310) compile out. `pmap_is_modified` returns false at the `PGA_WRITEABLE`
  test (pmap.c:8795-8796), and `pmap_ts_referenced` finds no mapping and returns 0. **On direct
  memory the API reports every page as untouched and unmodified, silently.** An `INVARIANTS` kernel
  would panic instead.
- Even on managed pages the cost does not fit the frame. Celeste exports about 3 GiB
  (09-graphics.md:453), which is 786,432 pages of 4 KiB per scan. The calls take the pv-list lock
  and the pmap lock for each mapping. Every cleared bit costs its own `pmap_invalidate_page`
  (pmap.c:9112, 9375), and `pmap_clear_modify` needs the page busied (pmap.c:9312). At least two
  calls per page at an ASSUMED 0.1 µs each come to about 160 ms per scan, five times the 33 ms
  frame.
- `pmap_mincore` is the only exported per-VA reader that accepts unmanaged PTEs
  (pmap.c:10074-10077), and it cannot clear the bits.

**Mechanism used here** (owner to confirm). For direct memory, the Probe A walker (section 5) is
both sensors. It reads and clears `PG_A` and `PG_M` in one pass over the submitting process's page
tables, then invalidates once per export. For 16 MiB or more, `pmap_invalidate_range` becomes
`pmap_invalidate_all` (pmap.c:3281, 3364-3366). It runs on KVM and on Mac TCG with no QEMU change.
- Managed exports keep the byte compare in the spike and are counted. Flexible memory is
  `MAP_ANON` (sce_vm.c:478), so it is managed, and a production sensor could use
  `pmap_is_modified` and `pmap_clear_modify` there.
- A page in the `populated` class counts as accessed and modified (conservative).
- The backend writes guest RAM through the host mapping (backing 0, vhost.rs:26-29), which sets no
  guest bit, so GPU output never comes back as DIRTY.
- **Alternative recorded, not built:** QEMU reads the KVM dirty log. It sees every guest CPU write
  to guest-physical memory through any alias, the direct map included. But it needs a QEMU patch,
  which is a new hook under ADR-011. It exists only on KVM, so the Mac would keep the byte compare.
  And it reports no accesses, so the read sensor still needs the walker.

**Reused from Probe A:** the walker, the knob, the boot tunables, presence tracking, the S0 scan
point, the `gpu__scan` cost record, the neighbour controls (which make the bits trustworthy on each
host) and the target-span join. **New:** the S0 result leaves the kernel on every submit instead of
as SDT aggregates. The backend publishes observed entries on demand, and modified bits drive the
mirror and texture refresh instead of the byte compare. Cs does not run S1 and S2, because
`s33pa1` already measures the execution-interval writes.

**Code points.**
- Kernel (`gc_exec.c`, `touch_probe=2`):
  - S0 sits in the revalidation block (gc_exec.c:686-691), before `gc_send` (gc_exec.c:702).
  - Its result goes out as `DIRTY` (0x23) `{va, size}` records for modified pages of GPU-readable
    exports. Accessed pages of GPU-writable exports go out as `DIRTY` records with bit 31 of `ctx`
    set, an encoding for the spike only.
  - Both go in one `opgpu_transfer` batch built like the MAP batch (gc_exec.c:540-551), so they
    reach the backend before the SUBMIT. Ranges are coalesced. Past a per-submit cap, the whole
    export is reported (conservative).
- Backend:
  - A `0x23` arm beside MAP, UNMAP and ATTR (dump.rs:311-334). Today 0x23 is refused at
    dump.rs:413-416.
  - `RamBacking` (vhost.rs:28-29) gains `revision`, `changes_since` and `generation` from a page
    generation table that DIRTY bumps. Today these are the trait defaults, which return None
    (memory.rs:45-57).
  - The mirror then selects candidates from `changes_since` (mirror.rs:869-873). It skips
    `read_changed` (mirror.rs:918-924; vhost.rs:68-71) where the generation is unchanged
    (mirror.rs:908-914), and native textures keep their version the same way
    (native_textures.rs:290-294). This is F1 in a live run (section 3.4).
  - T16 comes from DIRTY instead of the baseline compare at draw.rs:1622-1697.
  - The `(reason, entry)` policy in `flush_inner` (draw.rs:520-795) applies the Bs rows T1 and T2
    to observed entries.
  - **Check mode** (`OPGPU_S33_SENSOR_CHECK=N`): for the first N submits, today's byte compare runs
    and decides. The sensor's answer is only counted. This is the correctness pass.

**Gives up.**
- The scan reads the bits after the fact, so the first CPU read of each observed entry sees stale
  bytes. No check can find a missed read.
- Some writers set no bit in the submitting process's page tables: device DMA into guest memory
  (QEMU writes guest-physical pages), kernel writes through the direct map or a kernel alias, and
  other processes' aliases (section 5, Limits).
- A CPU write after S0 that the same submit's draws read is seen one submit late. This is F1's
  assumption (section 3.4), now made in a live run. A touch inside a scan's shootdown window can be
  missed.
- `DIRTY` becomes a freshness signal, which SPEC.md:388-393 rules out. Cs stays spike-only and
  measurement-only until an ADR changes that rule.

**Proof counters** (per submit, summed per frame):
- `sensor_ptes` and `sensor_scan_us` (from `gpu__scan`), and the backend's `dirty_apply_us`;
- `dirty_pages`, `dirty_ranges`, `observed_entries`, and `sensor_publications` with their bytes.
  Each publication stands for one late read;
- in check mode, `refreshed_pieces_sensor` against `refreshed_pieces_compare`. Also
  `sensor_missed_pieces`, changed bytes the sensor did not report (false negatives, must be 0), and
  `sensor_extra_pieces`, pieces reported with equal bytes;
- `sensor_managed_pages` (left on the byte compare), and C's `stale_samples`.

**Cost from the page counts** (ASSUMED rates). With `pg_ps_enabled=0`, a scan of 3 GiB walks
786,432 PTEs in 1,536 page-table pages (6 MiB).
- At 1-3 ns per PTE, that is 1-3 ms per scan on KVM. At two ctx 3 submits per frame (section 4),
  that is 2-6 ms per frame, up to a fifth of the budget before any publication. ctx 2 scans its own
  exports on each of its submits; their size is known after `s33pa1`.
- Under Mac TCG, an ASSUMED tenfold slowdown gives 20-60 ms per frame, which alone misses 33 ms.
  `s33pa1` measures only the Legion, so the Mac cost stays ASSUMED (risk row, section 9).
- With superpages, a scan walks about 1,536 PDEs, but then each write refreshes 2 MiB.

**Deferred to S34** (owner to confirm): the production sensors, their message encoding, and the ADR
that makes DIRTY a freshness signal.

## 4. Replay and capture

**Capture host.** Capture on the **Mac** (64 GiB), never in the Legion CT (9 GB, shared with an
8 GiB guest and the owner's services). Snapshots hold only protocol messages and pages
(capture.rs:849-981), so a Mac capture also replays on the Legion RADV.

**P0, capture size.**
- Stream records to disk as they are produced, instead of building the whole snapshot in memory and
  then encoding a second copy.
- Write all-zero 16 KiB chunks as zero records.
- Make files after the first in a window deltas: they carry only the chunks whose 128-bit hash
  changed since the previous retained file. The remaining chunks are covered by explicit "same"
  records, so the reader can check that every MAP span is covered.
- Lift the 256 MiB and 65536-MAP caps for context-scoped (`@CTX`) window snapshots only
  (capture.rs:869-870). The window byte budget still bounds the total.
- Streaming, deltas, the new record kinds (header flags=1) and the raised caps apply only to `@CTX`
  windows. Plain `START:COUNT` windows keep today's v1 files and caps, so S24 captures and the
  existing tests are unchanged.
- The reader streams records and moves pages: no whole-file read, no decode copy and no clone for
  the image. It keeps one reconstructed admission image plus the replay RAM, so `reconcile` keeps
  today's exact semantics.
- **The first action on day 1 is to measure the size of the first file.**

**P1, context-scoped windows.**
- `--capture-window START:COUNT@CTX`, accepting up to two windows (ctx 3 and ctx 2) with a shared
  byte budget.
- Submits from other contexts neither start nor abort a window, which replaces the abort at
  capture.rs:184-193.
- The harness forwards the option at syscore_explore.py:789-792 and validates it at
  syscore_explore.py:849-858.

**Flips and REGISTER.**
- Each snapshot carries the context's current registrations as REGISTER setup messages (the
  message format is at dump.rs:335-349; the accessor is display.rs:146).
- Every FLIP, REGISTER, UNREGISTER or POLICY message of the window context seen between window
  submits becomes an ordered record of the next file.
- The replay executes those records after the previous submit and before it reconciles the next
  admission. That is their live order: the admission snapshot was taken after them.
- The replay uses a virtual display clock that advances without sleeping, and times each flip
  (`flip_us`) as part of the frame. The live tick wait is measured separately (M-c, section 6).
- The replay prints a hash of the flipped buffer, read through `scanout::layout`
  (scanout.rs:49) and `Mappings::read` (memory.rs:312). This makes T12 and the flip correctness
  check possible.

**Masking main's publication bytes in retaining arms** (critique 2).
- A main pass on each replay host records two things per submit, keyed by backing id and offset of
  each 4 KiB run:
  - **published:** the runs that target publication wrote, with a hash of the bytes. The latest
    record per run is kept.
  - **patched:** the runs inside target spans that main's own `reconcile` had to write at the next
    admission, with the hash of the incoming bytes.
- Why both: every capture comes from the Mac, but stop rule 1 is decided on the Legion. Where RADV
  output differs from MoltenVK output, the incoming Mac bytes do not match main's Legion
  publication. Main's `reconcile` on the Legion then patches those runs, and they show up in the
  *patched* set.
- In Bs, Bl, C and C-async, `reconcile` does not write an incoming run that differs from replay RAM
  in either of two cases:
  - it equals main's latest publication of that run on this host;
  - main also patched that run at the same admission with the same incoming hash, and the Mac main
    pass did not patch it.
- Masked runs are counted as `masked_publication_bytes`, split into `masked_equal` and
  `masked_divergence`.
- **Why the Mac is the arbiter.** On the Mac, main's publication equals the capture's bytes
  (ASSUMED deterministic MoltenVK output; checked by the Mac fidelity counters). So a run the Mac
  main pass had to patch is a real CPU write, and it is never masked on any host.
- Any other difference, including one inside a retained span, is a real CPU write. It is applied,
  and T16 sees it.
- **Proof counter:** `unmasked_target_span_bytes` per arm, the incoming bytes written inside
  retained or target spans that were not masked. Expected ≈ 0 apart from real CPU writes. It is
  checked in the first masked Legion pass (day 3, section 8).
- Label runs are written identically by every arm and are never masked.

**Assertions.**
- `queued + immediate == executed` (critique 4).
- Immediate draws are timed separately (`immediate_us` for the launch and fault read,
  `immediate_store_us` for the plane store at the draw), and P5 covers their command buffers.

**Fidelity is defined on counters, not on time** (critique 9).
- Mac replay of main against the live Mac capture run, for the same submit IDs: `sync_reasons`,
  `batches`, `fence_waits`, `command_buffers`, `immediate_draws` and `target_written_bytes` must
  be equal.
- Mirror counters, ctx 3. Live rebuilds the mirror on every drawing ctx 3 submit (MEASURED `cfcA1`:
  `mirror_rebuild_ctx=1` every frame; t5-frame-cost.md:45-46), and the empty submits have no draws.
  So "equal on submits without a rebuild" would check no ctx 3 drawing submit.
  - Compared instead: `mirror_changed_revalidated` (vhost.rs:543), `read_set_bytes` (vhost.rs:543)
    and `mirror_checked_pieces` (vhost.rs:578). They do not depend on the rebuild.
  - `mirror_changed_entering` is rebuild-only. It is reported, not compared.
  - The ctx 3 mirror-refresh time has **no live counterpart**: live includes the rebuild's upload.
- Mirror counters, ctx 2: `mirror_changed_pieces` must be equal on submits without a rebuild.
- Time: replay `submit_us` against live `execute_us` minus the rebuild phases (`heap_parameters_us`
  and the rebuild's mirror refresh). The difference is reported, never corrected.
- The Legion replay of a Mac capture has no live counterpart with the same IDs. It is checked
  against the `cfcB1` per-frame shape (fact 2) and its time distribution.

**Statistics per frame index** (critique 12).
- Window size: ctx 3 COUNT 64 (32 frames at two submits per frame) if P0 allows, and at least 12
  (6 frames). The ctx 2 window is 30 submits.
- `WINDOWS=3` repeats every window. The median per frame index across repeats removes host noise.
  An arm's result is the median and IQR **across the n distinct frame indices**, with n stated.
- A frame is the run of submits up to and including the next submit with a non-zero `flip_token`,
  plus that frame's flip. The report joins each `sequence_flip` row to its frame by `submit_id` and
  adds its `flip_us` to the frame's sum (Brief 2b). In Bl and C the T12 publication runs inside
  `Runtime::flip`, so without this join their one plane per frame would be missing.
- One throughput pass without timestamps is followed by a separate timestamp and profile pass, as
  in bench-sequence.sh:41-50.

## 5. Probe A: guest CPU touches of target pages (U1)

This is a spike-only change to our own kernel (`kernel/sys/compat/orbis/dev/gc/`). It uses no
retail kernel material. The pinned FreeBSD tree is read for reference only and stays unmodified.

**Why accessed and dirty bits, not faults.** A fault-based probe both misses and invents touches
(fact 13):
- populate maps whole runs with `PG_A` set;
- prefault maps neighbours without a fault;
- the pages next to the VideoOut buffers are exactly such neighbours (fact 7).

Clearing `PG_A` and `PG_M` in place causes no faults. The hardware, or QEMU's page walk under TCG
(ASSUMED faithful, checked by the positive controls), then sets the bits on exactly the 4 KiB page
that is touched. This holds for PTEs that are **present** when the scan clears them. A PTE that is
absent at a scan can become present through a populate fault, which sets `PG_A`, and `PG_M` on a
write, on pages nobody touched (fact 13). `gc_pin` removes the user PTEs of every new export that
the GPU or the CPU can write, right before S0 (gc_exec.c:326), so this happens exactly on target
pages. The design below handles it.

**Design.**
- **Knob.** The sysctl `compat.orbis.gc.touch_probe`, off by default. The probe image boots with
  two existing FreeBSD tunables:
  - `vm.pmap.pg_ps_enabled=0`, so every user mapping is 4 KiB. The scan counts any `PG_PS` entry it
    meets as `superpage` and reports its touches at 2 MiB granularity. That count should be 0.
  - `vm.phys_pager_cluster=1` (phys_pager.c:214-218), so a populate fault maps only the faulting
    page. Watched pages are held resident by `gc_pin`, so a fault on one of them takes the soft fast
    path. That path marks only the faulting page and prefaults neighbours without `PG_A`
    (vm_fault.c:440-449). With the default cluster of 1024, a first touch of any non-resident page
    in the same 4 MiB of the direct-memory object would enter every absent watched PTE there with
    `PG_A`.
- **Presence.** Every scan records whether each watched PTE is present. Pages that became present
  between two scans are reported as a separate **`populated`** class, never as touches or dirties.
  With `vm.phys_pager_cluster=1` a populated watched page means a real fault on that page, but it
  stays a separate class so the join can show both counts.
- **Watched set.** Every GPU export of the submitting process (`sa->gpu_exports`,
  gc_exec.c:247-330). The process can be Celeste (ctx 3) or ShellUI (ctx 2).
  - GPU-writable exports (attr 0x20) are reported per page: these hold the targets.
  - GPU-read-only exports are reported as dirty counts per export range. This measures F1's
    assumption.
  - **Memory type (M-b).** Our kernel never sets MAP attr bits 8-11: `r->attr` is the CPU
    protection, the GPU protection, the scanout pin bit and `orbis_dce_label_map()`
    (gc_exec.c:298-299), and that last one returns only 0 or 0x1000 (dce_exec.c:184-196). So the
    probe emits one export record per watched export when the export set changes. The record holds
    the effective memory type as the VM query computes it: `attr->mtype`, or `direct_type` when
    that is `SCE_MTYPE_NONE` (sce_vm_query.c:57). The attr is found in `sa->mmap_attrs` the way
    `gc_pin` finds it (gc_exec.c:266).
- **Scan.**
  - It walks the user page tables itself from `pm_pmltop` through the direct map, with 4 or 5
    levels following `la57`, under `PMAP_LOCK`. It has to, because `pmap_pte` is static.
  - It records presence, `PG_A`, `PG_M` and `PG_MANAGED`, then clears the bits with an atomic
    compare-and-set loop so no concurrent update is lost, then calls `pmap_invalidate_range`.
  - It times itself (`sbinuptime`) and counts the PTEs it walks. That is the sensor cost Cs needs
    (section 3.5).
  - `PG_M` is cleared only on unmanaged PTEs (direct memory). Managed PTEs (flexible memory) have
    only `PG_A` cleared, and their writes are reported as unobserved. This avoids losing dirty
    state the page daemon needs.
- **Scan points.** Each submit is scanned three times, and each scan both reads and re-arms:
  - S0 at admission, after export revalidation and before `gc_send` (gc_exec.c:682-702). It
    arms, and its reading closes interval B (between submits) of the previous submit.
  - S1 when `gc_send` returns (gc_exec.c:702-704). It closes interval E (execution, including the
    EOP delivery).
  - S2 after `gc_retire_submit` (gc_exec.c:711-718). It closes interval C (completion through the
    flip request and retire).
- **Output.** Three SDT probes next to `gpu__phase` (gc_exec.c:43-44). They record no PCs, stacks
  or page contents. The kernel aggregates so that the records fit the dev-mode observer limits:
  - `sce:::gpu__scan(pid, ctx, submit_id, interval, ptes_walked, scan_us)`, one per scan;
  - `sce:::gpu__touch(pid, ctx, submit_id, interval, export_va, accessed, dirty, populated)`, one
    per export range with a non-zero count in that scan, plus per-page runs only for GPU-writable
    exports, capped at 64 runs per scan with an overflow count;
  - `sce:::gpu__export(pid, ctx, va, size, attr, mtype)`, one per export when the export set
    changes.
- **Collection.** The harness has a D clause only for `gpu-phase` (gpu_ipc_trace.py:256), and
  `gpu-phases.txt` was empty in `csnoop1` and `cmac13` (MEASURED). So the channel is not assumed:
  - Day 3 (worker): D clauses for the three probes in gpu_ipc_trace.py, and a parser that writes
    `gpu-touch.txt` next to `gpu-phases.txt` (gpu_capture.py:177 pattern), with unit tests.
  - Before day 4 (supervisor): a short dev-mode Celeste run must show `gpu-phase` and `gpu-scan`
    records in the run directory. If it does not, the probe run waits until it does.
  - **Size.** The dev observer refuses a part above 4 MiB (syscore_dev.py:747) and a window above
    302 s (syscore_dev.py:712). With the aggregation above, a Celeste frame is about 2 submits ×
    3 scans × a few records, roughly 3 KB of text (ASSUMED until the check run). The probe run uses
    the main binary, at about 2.3 s per Celeste frame (MEASURED `cfcB1`: 1600 ms ctx 3 plus 719 ms
    ctx 2). So 302 s holds about 130 frames and well under 4 MiB. That is more than the 30 frames
    U1 needs, so no longer window is collected.
- **Join.** The same run logs its target spans with `OPGPU_PROFILE_SYNC`:
  - the `attachment_publication` lines (draw.rs:486-487), which print only colour and depth tuples;
  - a new per-submit `phase=target_spans` line with every CB, DB, stencil and HTILE span the
    submit's draws used (day 3, worker);
  - the VideoOut registrations.

  The offline join classifies pages as VideoOut, other colour, depth, stencil, HTILE, label or
  other GPU-W, per interval and per context, with `populated` kept apart.
- **Positive controls.**
  - CPU writes to command buffers between submits must show dirty bits in GPU-read ranges.
  - The EOP label page must show an access in interval C or B.
  - **Neighbour control** (day 3 worker, run in `s33pa1`): a small native test program in the
    probe image uses System V shared memory with `kern.ipc.shm_use_phys=1`, which makes an
    `OBJT_PHYS` object with the same pager as direct memory (sysv_shm.c:733). The probe watches it
    through a debug sysctl with the same walker. The control runs before the title is launched,
    and the cluster tunable is set back to 1 before launch. Three checks:
    - a CPU touch of a page next to watched pages whose PTEs were removed, as `gc_pin` does,
      marks only that page as accessed; prefaulted neighbours may become present, but only as
      `populated` without `PG_A`;
    - a first touch of a non-resident page in the same 4 MiB as absent watched pages marks none of
      them with `vm.phys_pager_cluster=1`, and does mark them with the default cluster (which
      shows that the tunable matters);
    - a write marks `PG_M` only on the written page.
  - If a control is silent or fails on a host, the probe result is void on that host.

**Limits.**
- Touches through another process's page tables are not seen, nor kernel accesses through the
  direct map or another alias. The gc kernel alias is removed after the hold (gc_exec.c:317-319).
  copyin and copyout go through the user mapping and are counted (conservative).
- A touch inside the TLB-shootdown window of a scan (microseconds) can be missed. ASSUMED
  negligible at frame-level access patterns.
- The probe covers only the observed Celeste title frames. Rule R1 for other titles stays ASSUMED.
- The probe perturbs guest timing, so the probe run's frame interval is never used. The scan's own
  cost (`gpu__scan`) is used: it is the sensor cost of Cs.
- As a trigger, the scan is late: it observes after the fact. Used as the Cs read sensor, it
  switches a range to publish on demand only after the first read (section 3.5).
  - An exact, synchronous trigger for option (iv) would have to unmap retained ranges and publish
    on the fault. With the default phys pager cluster, a populate fault maps 4 MiB around any
    non-resident page, so the trigger could only work per backing object.
  - `vm.phys_pager_cluster=1` removes the populate problem, at the cost of one fault per
    first-touched page of direct memory. Prefault still maps up to 4 resident neighbours on each
    side without a fault (vm_fault.c:112-113, 449), so a per-page trigger would also have to keep
    retained pages out of prefault. That needs a kernel change that is not designed here (ASSUMED
    possible).
  - These costs are reported with option (iv).

## 6. Measurements and baselines

| Item | Run | What it gives |
|---|---|---|
| **No-draw baseline, existing** | `cnd1` (fact 14) | about 50 flips per second (ASSUMED mostly ctx 3): T0 ≈ 20 ms; the guest side is not the limit |
| **No-draw VM** with cadence lines (`--opgpu-no-draw`, Legion) | `s33nd1`, day 1 | what `cnd1` lacks: T0 per ctx 3 flip from `phase=flip` timestamps instead of a drop counter; ctx 2 submits and flips per wall-second and per Celeste flip (W2's multiplier); `flip_us` per flip and per ctx |
| **Main VM** with cadence logging (Legion) | `s33main1`, optional, day 5 if the Legion is free | main's ctx 3 flip interval. No verdict uses it (they use A and B\*), and `cfcB1` gives main's per-frame cost, so it runs last or not at all |
| **Capture run** (Mac, `OPGPU_PROFILE_SYNC=1`) | `s33capmac1`, day 1 | windows @3 and @2; K (distinct dirty targets per frame and their bytes), U3 (`ACQUIRE_MEM` coher/base/size), live counters for fidelity |
| **U4**: ctx 2 sync reasons | `cfcB1` log (exists) | compositor shape, read offline on day 1 |
| **M-b**: MAP attr bits 0-1 (CPU-R/W) and 12-15 (region kind) of every attachment span; memory type per export | attr bits: replay `sequence_map` lines, day 2. Memory type: Probe A's `gpu__export` records, day 4, because our kernel never sets attr bits 8-11 (section 5) | whether CPU observation is possible at all |
| **Sensor cost** for Cs | `s33pa1` `gpu__scan` and `gpu__touch` records | PTEs walked and µs per scan point; the target classes the CPU touched (a VideoOut buffer after its own flip excluded), which the Cs replay treats as observed (section 3.5) |
| **Cs replay** (variant `Cs`, F1, masked) | Legion replay, day 5 | E(Cs) = the Legion frame estimate below for variant `Cs` + Σ S0 scan µs per frame from `s33pa1`; flip hashes against main, as for the other arms |
| **Cs VM** (`touch_probe=2`, the tunables of `s33pa1`) | `s33cs1`, Legion VM, day 5 | E\*(Cs) and every Cs proof counter: check mode for the first 20 submits (10 frames), then at least 30 timed steady frames with cadence lines. The 4 KiB tunables also slow the guest, so E\*(Cs) is an upper estimate |
| **U2**: T# span aliases any earlier CB/DB span, keyed by backing span across submits, with an exact-view flag (format, tiling, pitch) | replay counter, day 3 | whether B needs T9 forwarding |
| **Cadence** in every VM arm | `phase=submit` and `phase=flip` lines | ctx 2 cadence per wall-second and per Celeste flip (critique 8) |
| **GPU time** | timestamp pass (P5 from day 3; day-2 passes have `gpu_batch_ns` only) | `gpu_batch_ns` plus P5 `gpu_other_ns` (`commands()` and immediate-draw command buffers); on the Mac, `gpu_batch_ns` is checked against `wait_us` once |

**What the replay cannot emulate for Cs.** The replay has no guest page table, so it has no bits.
- The write sensor is emulated from the capture deltas. Under masking, the unmasked `reconcile`
  runs are the CPU writes, and F1 turns them into generations, which is the DIRTY feed at 16 KiB
  (memory.rs:505-511). A real sensor also reports writes of equal bytes, so the replay's refresh
  work is a lower bound.
- The read sensor exists only in VM runs. The replay publishes `s33pa1`'s touched classes from the
  first frame, so it never reads late and is optimistic.
- Writers the sensor cannot see (DMA, direct-map writes) still appear in the deltas. Only the check
  mode of `s33cs1` can find false negatives.

**Per frame of an arm X:**
- serial S = Σ `submit_us` + Σ `flip_us`, with the `sequence_flip` rows joined by `submit_id`
  (section 4);
- CPU = S − Σ `wait_us`;
- GPU = Σ `gpu_batch_ns` + Σ `gpu_other_ns`;
- **bound(X) = max(CPU, GPU)**. C-async shows how much of the bound a real implementation
  recovers.

**Legion frame estimate:** E(X) = T0 + W3(X) + W2(X) + Wsw.
- W3 is the replay's ctx 3 serial time per frame.
- W2 is the replay's ctx 2 cost per submit times the ctx 2 submits per Celeste frame at the
  no-draw cadence (`s33nd1`).
- Wsw is the switch cost from counters, until S exists.
- The sum is an upper estimate (ASSUMED additive). The VM flip interval of the arm is the ground
  truth, and the difference between the two is reported.

**Floor table** (all from C/F1 unless noted):
- GPU;
- CPU preparation per draw, by the `sequence_other` phases;
- freshness, F0 − F1;
- publication, Bs − C and Bl − C, and per plane × K (HTILE handled as in section 3.2);
- waits, C − C-async;
- sensors (Cs): Σ S0 scan µs per frame (`s33pa1`, `s33cs1`), `dirty_apply_us` and the on-demand
  publications, against the refresh they remove (C-async F0 − F1);
- context switch;
- display `flip_us`;
- guest T0 (`s33nd1`, against `cnd1`);
- compositor W2.

Reference point: unemups4 renders Celeste at about 40 fps under HLE (owner fact).

## 7. Verdicts and stop rules

**Definitions.**
- E\*(X) is the Legion ctx 3 flip interval of arm X: the VM measurement minus the switch cost from
  counters, cross-checked against E(X).
- B\* is the admissible retaining arm: Bl if Probe A is clean (no CPU touch of a target page other
  than a VideoOut buffer after its own flip), otherwise Bs.

**Verdict on the question.** The first three rows partition every outcome, with no gap. The Cs row
is read on top of them and never replaces one:

| Verdict | Condition | Next step |
|---|---|---|
| **Meets 33 ms** | min(E\*(A), E\*(B\*)) ≤ 33 ms | ADR for the cheapest arm that meets it (A alone, if it does) |
| **Direction holds** | not met, and E\*(B\*) ≤ E\*(A) / 2 | ADR for the retaining design; plan-B beads for the remaining named floors |
| **Fails** | not met, and E\*(B\*) > E\*(A) / 2 | continue op-xe1.28; plan-B bead on the dominant floor, `--deps discovered-from:op-1y2.1` |
| **Cs qualifier** | E\*(Cs) ≤ 33 ms, E\*(B\*) − E\*(Cs) > 5 ms, and in `s33cs1` `sensor_missed_pieces` = 0 and `stale_samples` = 0 | option (vi) goes to the ADR next to B\*, with its late first read and its blind writers named; S34 builds the sensors. Otherwise Cs is reported and not proposed |

**B vs C vs Cs vs sensor cost**, on the replay and in the VM:
- E(Cs) − E(C-async, F1) is what the safety nets cost: the scan, the DIRTY apply and the on-demand
  publications.
- E(B\*) − E(Cs) is what they save against full correctness. At 5 ms or less (the margin of stop
  rule 3), Cs adds moving parts for nothing, and B\* is preferred (ADR-010).
- The write sensor pays only if Σ scan µs per frame is below the refresh it removes:
  `mirror_refresh_us` plus `texture_refresh_us`, C-async F0 − F1.
- The VM arm C waits at every sync point, while Cs carries C-async's overlap. So E\*(Cs) − E\*(C)
  is read together with C − C-async from the replay.

**Hypothesis (a)** holds if E\*(A) ≥ 330 ms and fails otherwise, with the value reported.

**Qualifier.** If bound(C-async) ≤ 33 ms, the rest of B\*'s distance is owned by the design
(waits and publication). If not, named floors outside publication dominate.

**Stop rules.**
1. **bound(C-async) for ctx 3 on the Legion replay is above 33 ms.** No publication policy alone
   can meet the target.
   - **Provisional at the end of day 2, final on day 3.** The day-2 pass runs without masking and
     without P5. Without masking, main's published bytes are written into retained spans, which
     raises C-async. Without P5, the GPU side is Σ `gpu_batch_ns` only, which lowers the bound.
     The masked rerun with P5 on day 3 (about 1 h, with `unmasked_target_span_bytes` ≈ 0 as its
     proof) makes the decision final.
   - The rule's actions only drop work and move time. A, Bs and Bl are built in either case, so day
     3 does not wait for the final reading.
   - If C-lite is used, the rule is read as in section 3.3.
   - Keep A, Bs and Bl, because they decide between "direction holds" and "fails".
   - Drop T9 forwarding and all presenter work.
   - Spend the freed time on floor attribution, and file the plan-B bead on the dominant floor.
2. **Freshness**, on replay quantities, because F1 exists only in the replay. E(X, F) is the Legion
   frame estimate of section 6 for arm X under freshness F.
   - If E(B\*, F1) meets a threshold that E(B\*, F0) misses (33 ms or less, or E(A, F0)/2 or less),
     the architecture needs a DIRTY feed.
   - Before Probe A has decided B\*, the rule is evaluated for both Bs and Bl, and applied to B\*
     once it is known.
   - Then file spike S34 under op-1y2: a kernel accessed/dirty-bit DIRTY feed, its exactness, and
     the execution-interval writes Probe A measured. F1's assumption is named in the result.
3. **Prefer Bs when it is cheap.** If E\*(Bs) − E\*(C) ≤ 5 ms per frame, including ctx 2's per-draw
   label publications, choose Bs: it needs no new assumption. Probe A still runs, for the risk map.
   HTILE draws are treated the same way in both arms (section 3.2), so the difference is
   publication only.
4. **U1 shows reads.** Bl is not admissible under R1. It stays as a measurement-only number for
   option (iv).
5. **Fallbacks.**
   - If P0 is not working at the end of day 1: capture ctx 3 at COUNT ≤ 12 with the raised caps,
     and replay on the Mac only.
   - If that also fails: VM arms only, and no per-pipeline GPU attribution.
6. **S.** If the verdict differs between the raw VM interval and the interval minus the switch
   cost, build S (3a+3b) and rerun the deciding arm. If no time is left, ask the owner.
7. **Time box.** At the end of day 5, unmeasured arms are listed as such. The owner is asked to
   extend, take plan B, or accept the risk in an ADR.

## 8. Day-by-day plan (5 days)

Hours are estimates (ASSUMED): worker hours for a brief include its tests; supervisor hours include
review. Machine rules (owner): one heavy job per machine at a time; on the Mac, the capture VM, the
probe kernel build and the timed replays never overlap worker builds; on the Legion, the CT runs
either one VM or one replay. Workers write in parallel worktrees; builds and tests run one at a
time.

**Day 1** (critical path: Brief 2a, review, capture, about 8 h)

| Step | Who, where | Hours | Needs |
|---|---|---|---|
| Brief 1: replay accounting | worker, Mac worktree | 3 | none |
| Brief 2a: capture P0/P1, flip and REGISTER capture, `read_window` | worker, Mac worktree | 5 | none |
| Brief 3: cadence lines, U3 | worker, Mac worktree | 2 | none |
| Review and merge 1, 2a and 3 into the spike branch | supervisor | 1.5 | each brief |
| Build the spike backend in the CT, then `s33nd1` | supervisor, Legion | 0.5 + 1.5 | Brief 3 |
| `s33capmac1`: windows `@3` (COUNT 64) and `@2` (COUNT 30); read the first file's size as soon as it exists | supervisor, Mac VM | 2 | 2a and 3; no worker builds meanwhile |
| U4 from `cfcB1`; K and U3 from the capture run's live log | supervisor, offline | 1.5 | the capture |

Brief 2b may be written once Brief 1 is merged, but it builds only after the capture VM is down.
`s33main1` is not on day 1 (section 6).

**Day 2** (the tightest day, about 11 h on the critical path)

| Step | Who, where | Hours | Needs |
|---|---|---|---|
| Brief 2b: streaming reader, flip and REGISTER replay, virtual clock, `flip_us` in the report | worker, Mac worktree | 4 | 1 and 2a |
| Retained table, C, C-async, HTILE on the GPU (shared by C, Bs and Bl) | worker, second Mac worktree | 7 | 1; 2b for its replay test |
| Mac replay of main: F0 shared, then the timestamp pass; fidelity counters; M-b attr bits | supervisor, Mac | 2.5 | 2b |
| Copy the capture into the CT if its size allows; Legion replay of main × F0/F1 | supervisor, Legion | 1 + 1.5 | 2b |
| Legion replay of C and C-async × F0/F1 with timestamps: **stop rule 1, provisional** | supervisor, Legion | 2 | the table |

- If the table does not replay by midday, C-lite and C-lite-async replace it (section 3.3).
- If the table lands late, the C and C-async Legion pass runs first thing on day 3. The provisional
  reading moves with it; the final reading stays on day 3.

**Day 3**

| Step | Who, where | Hours | Needs |
|---|---|---|---|
| Masking, the U2 counter, P5, the `phase=target_spans` line | worker, Mac worktree | 5 | the table |
| A (A2-A4), Bs and Bl; correctness passes (flip hashes against main; Bs target-span hashes at every label through a `write_release` hook on the replay backing) | worker, second Mac worktree | 7 | the table |
| Probe A kernel change, plus the Cs emission (`touch_probe=2`: S0 results as DIRTY records); D clauses and parser; the neighbour-control program | worker, kernel worktree | 5 + 2 | none |
| Main recording passes for masking (one window each) on the Mac and the Legion | supervisor, both | 0.5 + 0.5 | masking |
| Masked Legion rerun of C-async F0 with P5: **stop rule 1, final**; `unmasked_target_span_bytes` | supervisor, Legion | 1 | masking, P5 |
| Build the probe `orbis.ko` while the Mac is otherwise idle | supervisor, Mac | 1 | Probe A |
| SDT channel check: a short dev-mode Celeste run with the probe module | supervisor, Legion VM | 1 | the probe module |
| Mac replay of C and C-async (shared RAM) | supervisor, Mac | 1.5 | the table |

The Cs emission sits in the probe module, so one build and one SDT check serve both. It adds about
2 h to day 3's kernel path. If that runs late, the SDT check moves to the start of day 4, before
`s33pa1`.

**Day 4**

| Step | Who, where | Hours | Needs |
|---|---|---|---|
| Legion replay of A, Bs and Bl × F0/F1, before any VM | supervisor, Legion | 3 | day 3 |
| `s33pa1`: Probe A (`pg_ps_enabled=0`, `phys_pager_cluster=1`, ctx 2 and ctx 3), neighbour control | supervisor, Legion VM | 2 | the SDT check |
| VM arms A and C without S, at least 30 steady frames each, cadence lines | supervisor, Legion VM | 2.5 | none |
| Mac replay of A, Bs and Bl (shared RAM) | supervisor, Mac | 2.5 | runs alongside, a different machine |
| Cs backend: the 0x23 decoder, sensor generations in `RamBacking`, the observed-entry policy, check mode, replay variant `Cs` | worker, Mac worktree | 4 | the table; it builds only after the Mac replay |
| Review and merge Cs into the spike branch | supervisor | 0.5 | the Cs brief |

**Day 5**

| Step | Who, where | Hours | Needs |
|---|---|---|---|
| VM arms Bs and Bl, at least 30 steady frames each | supervisor, Legion VM | 2.5 | none |
| Legion replay of Cs (F1, masked, touched classes from `s33pa1`) | supervisor, Legion | 1 | the Cs brief, `s33pa1` |
| `s33cs1`: Cs VM run, check mode, then 30 timed frames | supervisor, Legion VM | 2 | the Cs brief, the probe module |
| Stop rule 6: build S and rerun the deciding arm, only if the verdict depends on it | worker, Legion VM | 3 or more | ask the owner if no time is left |
| `s33main1`, only if the Legion is free | supervisor, Legion VM | 1.25 | none |
| Results, proposed rule text, ADR-018 draft, risk rows, op-xe1.28 re-plan, follow-up beads | supervisor | 4 | all |

**Cost of Cs.** About 6 worker hours (2 on day 3, 4 on day 4), 1 supervisor hour of review and
3 hours of Legion time on day 5. Days 1 and 2 and the final reading of stop rule 1 on day 3 do not
change, so the deciding C/C-async measurement keeps its place. Day 5's Legion load grows from
2.5 h to 5.5 h. S (3 h or more) would not fit on top, so if S is needed, `s33cs1` gives way.

**What gives first** if a step overruns, in this order:
1. the Mac replays of A, Bs and Bl (the Legion replay decides);
2. `s33main1`;
3. `s33cs1` (Cs then rests on its replay row, with no check mode);
4. F1 for Bl;
5. the C VM run (stop rule 3 then uses E(Bs) − E(C) from the replay);
6. U2, which feeds only T9 forwarding.

Never dropped: `s33nd1`, the capture, the Legion replay of C, C-async, A, Bs and Bl, `s33pa1`, and
the A, Bs and Bl VM runs (Bl is always measured). The Cs replay (1 h) runs too; without `s33pa1` it
has no touched classes and says so. Whatever is still missing at the end of day 5 is handled by
stop rule 7.

## 9. What the result must contain for the owner's ADR

1. Runs by label, binaries (commit), capture shape (files, sizes, n frames) and the fidelity
   counters.
2. The floor table (section 6).
3. Arm tables for the Legion replay, the Mac replay and the Legion VM.
   - Per arm: ctx 3 per frame, ctx 2 per Celeste frame, the flip interval, bound(X) and E(X),
     against E\*(X).
   - Cs rows from the replay and from `s33cs1` (section 3.5), next to B\* and C, with the sensor
     cost, the check-mode counters and the late reads.
   - Median and IQR across n frame indices.
   - The proof counters, and the flip and label hash results.
4. The observation inventory with measured counts: K, U1 (the Probe A table per class, interval and
   context, with `populated` apart, and the controls), U2, U3, U4 and M-b (attr bits and memory
   type).
5. The proposed publication rule as replacement text for:
   - 09-graphics.md:239-243 and 309-311;
   - SPEC.md:236-243;
   - SPEC.md:388-393, if F changes.

   With it: the trigger table T1-T16 and the observer each trigger protects, and what stays
   ASSUMED (R1, and the retail timing at SPEC.md:547-554).
6. Options with their moving parts (ADR-010), each with its measured E\* and what it gives up:

   | Option | Moving parts |
   |---|---|
   | (i) A only | none new |
   | (ii) Bs | retained table |
   | (iii) Bl with R1 | table and an ASSUMED rule |
   | (iv) Bl with a kernel publication trigger | table, unmap/fault trigger (per backing object; per page only with `vm.phys_pager_cluster=1` and retained pages kept out of prefault), a runtime↔kernel message |
   | (v) any of these plus a DIRTY feed | kernel accessed/dirty scan, `DIRTY` 0x23 |
   | (vi) Cs: fast by default with sensors (owner decision) | table, unwaited batches, a kernel page-table walk of every export per submit as read and write sensor (the per-page pmap API only for managed exports), `DIRTY` 0x23 as a freshness signal (a change of SPEC.md:388-393) and a read-sensor message; the first CPU read of each observed entry is stale; writers that set no page-table bit are not seen |

7. A draft ADR-018 (the next free number) or a chapter 09 amendment, for the owner to choose.
8. Rows for 15-risks.md: generalising U1, Probe A's coverage limits, DIRTY-feed exactness, retail
   timing, the switch cost assumed additive, the Cs read sensor's lateness, the writers the Cs
   sensors cannot see, and the Cs scan cost under Mac TCG.
9. A re-plan of op-xe1.28 steps 2-8 (which survive, which merge into B, which are dropped).
   Follow-up beads: S34 (the DIRTY feed), the D3 presenter from the retained image, the D4 display
   timeline instead of sleeping on the worker, batch chaining if `wait_us` ≫ GPU time, and the
   gameplay window once host input exists.

## 10. Critique disposition

| # | Problem | Decision | Where |
|---|---|---|---|
| 1 | arms not cumulative; B without A4 publishes on every draw | main ⊂ A ⊂ Bs ⊂ Bl, C ⊇ A; T10 publications from attachments ≈ 0 as a proof counter | §3 |
| 2 | `reconcile` feeds main's published bytes to retaining arms as CPU writes | a main pass per host records published runs and the target-span runs its own `reconcile` patched; retaining arms mask both, with the Mac main pass as the arbiter for real CPU writes; `unmasked_target_span_bytes` ≈ 0 as the proof | §4, §7 rule 1 |
| 3 | C is not an upper bound while every submission waits | C-async arm; HTILE on the GPU in C; bound = max(CPU, GPU); stop rule 1 on the bound | §3.3, §6, §7 |
| 4 | the replay stops at the first immediate draw | assert `queued + immediate == executed`; `immediate_us` and `immediate_store_us`; P5 covers their command buffers; HTILE on the GPU in Bs, Bl and C | §3.2, §4; day 1 |
| 5 | the capture can exhaust the CT; MAP-count cap | capture on the Mac; streaming plus delta; window-only caps lifted; reader moves pages; first-file size measured first | §4; day 1 |
| 6 | no flips or REGISTER in the replay | registrations captured as setup and display messages as ordered records; virtual clock; flip hash | §4 |
| 7 | the fault probe races and is not exact | accessed/dirty-bit scan armed at admission, three scan points, presence tracked (`populated` class), `pg_ps_enabled=0` and `phys_pager_cluster=1`, neighbour control, ctx 2 covered, spans logged in the same run, output channel checked before day 4; memory type per export from the probe, because our kernel never sets attr bits 8-11 | §5, §6 |
| 8 | no no-draw baseline; compositor cadence not constant | `cnd1` already gives about 50 flips per second; `s33nd1` adds per-flip, per-context cadence and `flip_us`; cadence in every VM arm; verdicts on the ctx 3 flip interval; ctx 2 label publications counted in Bs | §2 fact 14, §6, §7 |
| 9 | the fidelity check fails by construction | fidelity on counters, with rebuild-independent mirror counters for ctx 3; time against live minus rebuild phases | §4 |
| 10 | removing one flush reason exposes the next | proofs by `fence_waits`, `command_buffers`, `batches` | §3 |
| 11 | the base moved | branch from 32919bee (spike base faa735ec); A1 is in main; citations re-read | header, §3.1 |
| 12 | IQR measures host noise; title screen only | median per frame index; n distinct frames (COUNT up to 64); title-only limit stated | §1, §4 |
| 13 | F1 hides an assumption | named in §3.4 and stop rule 2; measured by Probe A's dirty bits | §3.4, §5, §7 |
| 14 | the U2 counter is too narrow | keyed by backing span across submits, with an exact-view flag | §6 |
| 15 | thresholds do not match the question; gap between A/3 and A/2; Bl conditional | three verdicts that partition the outcomes; Bl always measured, with T1 publishing nothing; stop rule 2 on replay quantities | §3, §7 |
| 16 | the time box will not hold | hour estimate per step; Brief 2 split; `s33main1` optional; masking, U2 and P5 on day 3; stop rule 1 provisional on day 2 and final on day 3; C-lite at midday of day 2; S only if the verdict depends on it; a drop order | §3.3, §7, §8 |

### Owner additions

| Date | Decision | Disposition | Where |
|---|---|---|---|
| 2026-11-04 | Add arm Cs, C-async plus a read and a write sensor, to price "fast by default with safety nets" next to B and C. Preferred mechanism: the per-page pmap API in our kernel, with the result sent over `DIRTY` 0x23 | The pmap API cannot see direct memory (unmanaged pages; silent without `INVARIANTS`) and costs too much per page. So the Probe A walker is both sensors, and the API is kept for managed exports (owner to confirm). The KVM dirty log is recorded as the alternative. `DIRTY` is spike-only and measurement-only until an ADR. Cs is measured on the replay (write sensor from the capture deltas) and in `s33cs1`, and it gets a qualifier row in the verdicts. It costs about 6 worker and 4 supervisor hours inside the box, and the deciding C/C-async measurement keeps its place | §3.5, §6, §7, §8, §9 |

## Results

2026-11-04. The spike ended on day 2 under stop rule 1, inside its time box. Verdict (owner,
2026-11-04): **publication alone is not the floor**. The incremental work continues, with plan-B beads
on the dominant floors. Every arm number comes from the replay of one Celeste title window. No VM
arm ran, so no E\* value exists. Section 7's E\* conditions are therefore read here on the replay's
ctx 3 serial submit time. READ citations are at main 8a9d5551 (code as at 32919bee) unless they name
the spike commit 35b53321.

### Runs

- **Capture** `s33capmac1` (Mac, MoltenVK, spike 711f3605). The ctx 3 window covers submits 300-363
  (64 submits, 22-draw frames, 1.55 GB of delta files). The ctx 2 window covers submits 10000-10029
  (30 submits, 0.17 GB). Live, the ctx 3 frame executed in 348 ms (mean of 30 frames), and the title
  flipped 0.20 times per second.
- **Replays** of the ctx 3 window, run set `s33rep`. Each has 3 windows of 31 frames plus one
  timestamp pass, so n = 31 frame indices.
  - Legion (RADV, Phoenix iGPU): main; Clite and Cliteasync; C and C-async of part 2a; C and C-async
    of part 2b.
  - Mac (MoltenVK, shared RAM): main (spike 2216939e) and C-async of part 2b.
- **Arms as built** on the spike branch:
  - Clite and Cliteasync (part 1, a5adb90a) skip publication but keep the guest LOAD.
  - C and C-async of part 2a (f7d4065a) keep a retained colour table. They publish only at the flip
    (T12) and on a fault (T3). Depth, stencil and HTILE draws stay immediate.
  - Part 2b (35b53321) adds depth, stencil and HTILE to the table and moves the HTILE clear into the
    GPU batch (READ s33.rs:81-83 at 35b53321).
  - The async arms continue the batch at GPU-internal sync points instead of ending it (READ
    draw.rs:417-426 at 35b53321). They still wait at the structural reasons `attachment_switch`,
    `depth_switch_or_cpu_change` and `resource_budget` (READ s33.rs:135-140 at 35b53321).
  - Every arm except main includes A3 and A4 (READ s33.rs:75-80 at 35b53321).
  - A, Bs, Bl and Cs were not built. The variant parser refuses them (READ s33.rs:37-39 at 35b53321).
- **Live counters:** `cfcA1` and `cfcB1` on the Legion (fact 2).
- **No-draw runs:** `cnd1` and `s33nd1` on the Legion, `s33ndmac1` on the Mac.
- **Fidelity.**
  - The Mac replay of main takes 213 ms per frame; live took 348 ms. Live adds the context-switch
    mirror rebuild, and the replay never switches (fact 10).
  - Admission `reconcile` on the Mac patched 0.12 MB of 3221 MB compared in main and 3.83 MB in
    C-async (MEASURED). So the overstatement from the missing masking is small on the Mac. It was
    not measured on the Legion.

### Arms

**Legion replay**, ctx 3, ms per frame, means over 3 × 31 frames (MEASURED, `s33rep`; "–" means not
recorded):

| | main | Clite | Cliteasync | C 2a | C-async 2a | C 2b | C-async 2b |
|---|---|---|---|---|---|---|---|
| frame | 819 (806 of submits) | 637 | 622 | 701 | 619 | 480 | 459 |
| other (CPU preparation) | 281 | – | 236 | – | 227 | 117 | 116 |
| refresh (mirror and texture compare) | 215 | – | 146 | – | 145 | 137 | 137 |
| wait (fences) | 173 | – | 156 | – | 158 | 167 | 143 |
| tiling | 58 | – | 53 | – | 64 | 26 | 30 |
| staging | 45 | – | 30 | – | 22 | 34 | 32 |
| writeback | 33 | – | 0 | – | 3 | 0 | 0 |
| batches / command buffers / fence waits | 10 / 22 / 22 | – | – / – / 14 | – | 6 / 18 / 18 | 11.6 / 11.6 / 11.6 | 6 / 6 / 6 |
| queue idle | 558 | – | 448 | – | 407 | – | 264 |
| immediate HTILE draws (`immediate_us`) | 4 (112) | – | 4 (155, + store 29) | – | 4 (99) | 0 | 0 |
| timed GPU: batches / draws | 88.6 / 41.4 | – | – | – | 74.7 / 42.6 | 164.0 / 111.3 | 143.0 / 109.3 |

- The 2b columns are serial submit time. Their flip adds about 6 ms, which is where the T12
  publication runs.
- Legion timed GPU sums the batch and draw timestamps of the timestamp pass over its 64 flips,
  warm-up included (main's draws: 41.4 ms). The 39 ms in the op-1y2.1 notes is the per-pipeline sum:
  the replay summary's per-pipeline totals over 31 frames, without warm-up (MEASURED, recomputed for
  `s33rep` main: 39.2 ms). The Mac table uses the per-pipeline sum.
- Counters per frame, Cliteasync:
  - 92.8 MB of publication skipped;
  - 10 sync points (`attachment_switch` 4, `htile_visibility` 4, `depth_switch` 1, `eop` 1) and 14
    fence waits;
  - async continues at `acquire_mem` 4 and `host_read_alias` 7;
  - a 248 MB read set: A4 removed main's 273 MB of attachments from its 521 MB.
- C and C-async are measurement-only. C-async 2a counted stale samples per frame: T# 4, V# 4, depth 3
  and host 7. The host samples are the known false positives of the missing A2 extent. So their
  frames are not correct output, and their times are lower bounds for a correct design.
- Main → Clite (819 → 637 ms) prices publication together with A3 and A4. The replay cannot separate
  them.

**Mac replay**, ctx 3, ms per frame (MEASURED, `s33rep`):

| | main | C-async 2b |
|---|---|---|
| frame, median (IQR), n = 31 | 213 (5.6) | 149 (21.6) |
| serial submit time, mean | 214 | 155 |
| wait | 73.6 | 77.1 |
| other | 77.7 | 48.6 |
| tiling | 28.0 | 12.4 |
| refresh | 22.9 | 9.4 |
| staging | 5.9 | 7.1 |
| writeback | 6.0 | 0 |
| target loads | 14 | 6 |
| timed GPU: batches / draws (31 frames, warm-up excluded) | 31.4 / 13.1 | 64.1 / 52.3 |
| the 6-vertex draw of pipeline `77844a4913058f7b` | untimed (immediate) | 37.6 |

Mac `other` split, main → C-async 2b:
- `pipeline_draw_prepare` 35.0 → 30.1;
- `native_compile_attachments` 3.9 → 7.3;
- publication 13.2 → 2.0;
- `draw_residual` 12.7 → 0.1.

**GPU time.**
- The earlier figures, 39 ms on the Legion and 13 ms on the Mac, were undercounts.
  - Timestamps exist only inside draw batches (READ graphics/vulkan/src/batch.rs:1112-1125).
  - Main's four HTILE draws are immediate (READ graphics/runtime/src/draw.rs:1568), so they are not
    timed.
  - In part 2b these draws join the batch. Timed GPU then rises to 143 ms per frame on the Legion and
    64 ms on the Mac, with no new work.
- In Legion C-async 2b, the fence wait of the normal pass (143 ms) equals the timed batches of the
  timestamp pass (143.0 ms). So the timestamp mode does not inflate GPU time measurably.
- One pipeline accounts for the rise: `77844a4913058f7b`.
  - Its 6-vertex 1920×1088 draw takes 47.2 ms on the Legion and 37.6 ms on the Mac. Its 594-vertex
    draw takes 20.1 ms on the Legion.
  - On the Legion every other pipeline is unchanged between main and 2b, within 0.1 ms.
  - Without this pipeline, the draws take about 42 ms per frame on the Legion and about 15 ms on the
    Mac.
- So the Mac GPU fits 33 ms only after that pipeline is fixed. 16.7 ms needs more than that.
- On the Mac, per-draw timestamps inside a render pass are unreliable: the 594-vertex draw reads 0 in
  most frames. Batch totals are reliable (MEASURED; the cause is ASSUMED).

**Live, Legion** (`cfcB1`): ctx 3 executes in 1600 ms, and the compositor takes 719 ms per Celeste
frame, about 2.3 s in all.
- Live ctx 3 exceeds the replay by about 800 ms. The measured part is staging, 415 ms live in
  `cfcA1` against 45 ms in the replay.
- Attributing the rest to the context switch is ASSUMED. The capped CT, which is shared with the
  running guest, is not excluded.

### No-draw baselines

- **Legion `s33nd1`** (spike backend with cadence lines, `--opgpu-no-draw`). Over the last 3000
  Celeste flips:
  - 41.7 flips per second;
  - mean `flip_us` of 13.2 ms;
  - ctx 2 at 55.3 submits per second;
  - ctx 3 submit execute of 0.03 ms (MEASURED).
- `cnd1` gave about 50 flips per second, read from the presenter's drop counter (ASSUMED mostly
  ctx 3).
- The flip's vsync wait sleeps on the single worker (READ graphics/runtime/src/display.rs:209-224,
  clock.rs:15-26). In no-draw mode, about 550 ms of every second of worker time goes to flips.
- Reading: on the Legion the guest side allows about 42 fps. It is not the limit for 30 fps.
- **Mac `s33ndmac1`** (TCG guest): Celeste at the title flips about once per second (flips 150-269
  over 116 s), with ctx 2 at 45 submits per second (MEASURED).
- Reading: under TCG the guest CPU alone limits Celeste to about 1 fps. That is 60 times short of the
  60 fps goal on the reference host (01-system.md:27-32). This floor belongs to S32 (`op-xe1.26`),
  not to the draw path.

### Stop rule 1, and why A, Bs and Bl were not built

bound(X) = max(CPU, GPU), with CPU = serial − wait (section 6):

| Arm | CPU | GPU (timed) | bound |
|---|---|---|---|
| Legion C-async 2a (day-2 provisional reading) | 619 − 158 = 461 | 74.7 + untimed immediate | 461 |
| Legion C-async 2b | 459 − 143 = 316 | 143 | 316 |
| Mac C-async 2b | 155 − 77 = 78 | 64 | 78 |

Every bound is above 33 ms. **Stop rule 1 fires on both hosts: no publication policy alone can meet
the target.**

The reading stays provisional as section 7 defines it, because masking and P5 were not run. Neither
can change it:
- Masking only removes `reconcile` writes into retained spans. `other` alone is 116 ms on the Legion
  and 49 ms on the Mac, above 33 ms, and it does not depend on `reconcile`. On the Mac, unmasked
  `reconcile` patched 3.83 MB in C-async.
- P5 adds `gpu_other_ns`, which can only raise the GPU side.

**Why the A, Bs and Bl build stopped.** Stop rule 1 kept these arms to decide between "direction
holds" and "fails". The measurements decide that without them:
- A retaining arm does at least C-async's work: it publishes where C-async does not, and it waits
  where C-async continues. So E(B\*) ≥ E(C-async). This is ASSUMED. C-async drops publication and
  waits, but as built it lacks A2, the exact host-read extent: the arms include A3 and A4 only
  (READ s33.rs:75-80 at 35b53321), and C-async's stale host samples are A2's false positives. Every
  B arm includes A2 (section 3: A = main + A2 + A3 + A4, Bs = A + the table). What A2 saves was not
  measured, so a B arm may undercut C-async by that much.
- A only removes work from main (A2-A4), so E(A) ≤ E(main), equally ASSUMED.
- "Direction holds" needs E(B\*) ≤ E(A)/2, so main would have to take at least twice C-async.
  - Legion: 806 ms against 2 × 459 = 918 ms, so no.
  - Mac: 213 ms against 2 × 149 = 298 ms, so no.
- Live, the compositor and the context switch add to every arm. Adding the same term to both sides
  makes halving harder, not easier.
- "Meets 33 ms" is excluded by the bound.

So, under these assumptions, the verdict is "fails" whatever A, Bs and Bl would measure. On
2026-11-04 the owner approved stopping the build and spending the time on floor attribution.

**Hypotheses.**
- (a) holds on the Legion, where section 7 defines it. An arm that publishes at sync points costs at
  least C-async, 459 ms on the Legion replay, which is above the 330 ms threshold (ASSUMED
  E(A) ≥ E(C-async), with the same A2 caveat). On the Mac, the reference host (chapter 01), main's
  replay takes 213 ms, about 6 times 33 ms rather than an order of magnitude.
- (b) fails. Without publication the frame is 459 ms on the Legion and 149 ms on the Mac, not tens of
  milliseconds. On both hosts the CPU side, not the GPU, is the larger part.

### Floors

Per ctx 3 frame, best arm (C-async 2b). Main is in brackets. MEASURED unless marked.

| Floor | Legion | Mac | What it is | Bead |
|---|---|---|---|---|
| Per-draw CPU preparation (`other`) | 116 [281], 5.3 ms per draw | 49 [78] | Legion split: `pipeline_draw_prepare` 47 [79], `native_compile_attachments` 33 [37], readback 20 [45], publication 7 [46]. In code (READ at 35b53321): a new render pass and framebuffer for each depth draw (graphics/vulkan/src/lib.rs:821-829); shader modules looked up by the full SPIR-V of both stages on every draw (lib.rs:445 → pipeline.rs:690); and the HTILE plane loaded at every LOAD (graphics/runtime/src/draw_htile.rs:104). The 22 draws are the same every frame | `op-1y2.4` |
| Mirror and native-texture byte compare (`refresh`) | 137 [215] | 9 [23] | Every draw compares its read set again: on the Legion, 248 MB of mirror pieces and 245 MB of native-texture blocks per frame. Live RAM has no generation (SPEC.md:388-393). The Mac imports guest RAM, so its compare is about ten times cheaper | `op-1y2.3` (S34) |
| Fence waits (`wait`) | 143 [173], 6 waits | 77 [74] | Every submission waits on its fence (READ graphics/vulkan/src/lib.rs:1385-1411). C-async continues the batch, but every batch still waits (READ batch.rs:1180 at 35b53321). So the GPU runs serially with the CPU, and the Legion queue is idle 264 ms per frame. The overlap that would hide this is unmeasured | `op-1y2.5` |
| One translated full-screen draw | 47 of 109 ms of draws | 38 of 52 | Pipeline `77844a4913058f7b`. That the cost is in the translation, not the hardware, is ASSUMED until the bead measures it | `op-1y2.2` |
| Compositor sync points (live only) | ctx 2: 600-719 per Celeste frame (`cfcA1`, `cfcB1`), of which 486-544 is the context-switch rebuild | not measured | Each compositor draw ends at a label, which costs a fence, a publication and a reload. The rest is about 4-15 ms per label (ASSUMED arithmetic over 15 draws) | `op-xe1.28.11`; switch: `op-xe1.28.5`, `op-xe1.28.6` |
| Flip wait on the single worker | 13.2 ms per flip (no-draw) | not measured | The vsync sleep runs on the only worker. A late frame still waits for the next tick: `tick = now/period + 1`, and at least `last + 1` (READ display.rs:211-222) | `op-1y2.5` |
| Depth tiling on the CPU | 30 [58] | 12 [28] | GPU tiling covers D16 only (READ draw.rs:3360) | `op-xe1.28.9` |
| Staging and allocations | 32 [45] | 7 [6] | New Vulkan buffers for every batch. `cfcA1` counted 161 per frame, costing 75 ms | `op-xe1.28.8` |

Not measured:
- freshness F0 − F1 (no F1 run; S34 measures the sensor directly);
- the context switch, which the replay never does;
- `flip_us` with draws.

### Comparison with unemups4

unemups4 is the owner's HLE emulator. The facts below are READ in its repository and its backlog
notes at unemups4 `6774735`; that nothing changed since the owner's run is ASSUMED.

**Speed** (owner fact, 2026-11-04).
- It runs Celeste at 35-40 fps in gameplay and 60 fps in the menu, on the Legion with an NVIDIA RTX
  4060. Its guest runs through x86jit.
- Its backlog records guest execution of 19.8-22.7 ms per frame at 34.6-39.0 fps (TASK-227). The
  display side takes about 5.6 ms per flip (TASK-203).
- So its backend costs about 5-6 ms per frame. Our Legion replay of main takes 806 ms on the same
  CPU, about 150 times more, and C-async takes 459 ms.
- The GPUs differ (a discrete RTX 4060 against the Phoenix iGPU), so only the CPU side compares like
  for like.

**Where its speed comes from:**
- **Direct pointers.** Guest memory is the emulator's own memory, read through host pointers with no
  translation. opgpu also reads guest RAM through a host mapping (READ
  graphics/runtime/src/vhost.rs:25-27). So the access itself is not the difference; what is done per
  access is.
- **A JIT write barrier.**
  - Compiled guest stores test a bitmap with one bit per 4 KiB page (`watch_range`, x86jit
    `03b7326`, the commit unemups4 pins, x86jit-core/src/memory.rs:721).
  - The dirty set is drained once per submit (crates/gnm/src/timeline.rs:435-447).
  - Only index buffers, textures and shader code are watched. Vertex and constant data are copied
    again on every use, because watching them saved nothing (crates/gnm/src/cache/mod.rs:232-261).
- **No render-target write-back.** `ReadbackPolicy::Off` is the default
  (crates/core/src/gpu.rs:2207-2215), so targets stay on the host GPU.
- **Asynchronous submits.**
  - A guest submit pushes onto a ring and returns (crates/gnm/src/timeline.rs:435-447), in about
    0.5 ms (TASK-240).
  - Each frame has one command buffer, one submit and one fence.
- **A display thread** paces flips and sleeps only when a flip is early
  (crates/gpu/src/display.rs:132-165).

**What we do not copy:**
- withheld EOP labels: a per-title fence policy, which the S11 rules in chapter 09 forbid;
- `WAIT_REG_MEM` treated as always satisfied;
- both display buffers in one host image;
- no write-back at all: our presenter reads guest RAM, and a CPU reader would see stale bytes;
- silently dropped draws.

**Reading.**
- The VM forces only one thing: the host cannot see guest CPU stores, so freshness needs a compare or
  a sensor (S34).
- The rest is our rules or our implementation: the volume of the per-draw compare, serial fences, Vulkan
  objects created per draw and the flip wait on the worker.
- On the Legion our guest runs natively under KVM and flips 42 times per second without draws. So the
  gap to unemups4 there is entirely in opgpu.

### Observation inventory

Not collected. Probe A and its SDT channel were not built, and U2, U3, U4, K and M-b were not read
out, because no retaining design is proposed. Fact 3 (`csnoop1`) stays the inventory: in a Celeste
frame, only two points let anything other than the GPU see target bytes.

### What was not done

- **Probe A** (U1): the kernel page-table walker, the neighbour controls and `s33pa1`.
- **Arms A, Bs and Bl.** So there is no B\*, no T1-T16 policy in code, no replacement rule text and
  no ADR-018 draft. None is needed without a retaining design.
- **Masking and P5.** That is why stop rule 1 stays provisional; see above for why it cannot flip.
- **Cs.** Neither the replay variant nor the VM run `s33cs1` was built. The sensor design moves to S34
  (`op-1y2.3`). It carries the finding that the FreeBSD per-page pmap API cannot see direct memory
  (section 3.5).
- **F1 runs**, so the freshness floor was not measured.
- **The VM arms and `s33main1`**, so there are no E\* values. The Mac replays of Clite, Cliteasync
  and the 2a arms were not run either.
- **Stop rule 6 (S):** not needed.

### Verdict

- **Fails** (section 7): no arm meets 33 ms, and a retaining design cannot halve the current frame
  (ASSUMED, with the A2 caveat above).
- **Owner verdict, 2026-11-04:** publication alone is not the floor. The publication rules stay
  (chapter 09, amendment 2026-11-04).
- The plan-B beads target the dominant floors:
  - `op-1y2.2`: the translated full-screen draw of pipeline `77844a4913058f7b`;
  - `op-1y2.3`: S34, guest-kernel write tracking instead of the per-draw compare;
  - `op-1y2.4`: a cache for per-draw CPU preparation;
  - `op-1y2.5`: backend concurrency, with flips and their vsync wait off the single worker and guest
    submits queued;
  - `op-xe1.28.11`: the compositor's one-draw-per-sync-point submits.

**op-xe1.28 re-plan** (section 9, item 9). Nothing merges into a retained-target design, because none
is adopted.
- **Steps 2 and 4** (`op-xe1.28.4`, `op-xe1.28.7`) survive. Every non-main arm already includes them.
  On the Legion, refresh fell from 215 to 146 ms and the read set from 521 to 248 MB, a saving of
  about 70 ms. That is below the 103-220 ms that `t5-frame-cost.md` assumed.
- **Steps 3a and 3b** (`op-xe1.28.5`, `op-xe1.28.6`) survive. Their cost exists only live: the ctx 2
  rebuild takes 486-544 ms.
- **Steps 5 and 6** (`op-xe1.28.8`, `op-xe1.28.9`) survive. On the Legion's best arm, staging is
  32 ms and tiling 30 ms.
- **Step 7** (`op-xe1.28.10`) stays gated by M2.
- **Step 8** is `op-xe1.28.11`.
- From the follow-ups in section 9:
  - the D3 presenter from a retained image is dropped, because there is no retained image;
  - the D4 display timeline and batch chaining go into `op-1y2.5`;
  - the gameplay window waits for host input (T8).
