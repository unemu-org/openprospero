# S34: guest writes and GPU input generations (op-1y2.3)

2026-11-14, phases 1–4: design, prototype and performance revisions. Base `f0821ee4`,
branch `spike/s34-write-tracking`. Everything remains uncommitted.

**Supervisor decision, phase 2:** harvest at backend submit ingress. A guest
store ordered before the submit must be visible to that submit. A store racing
with GPU execution may be seen or missed by that submit, as on console hardware
where a CPU writes memory while a GPU reads it. Such a store must invalidate the
next submit's cached copy. This replaces phase 1's quiescent read epoch.
Phase 3 defers the harvest until a submit first consults the ledger. Guest
CPUs rendezvous only when dirty/new physical pages need re-arming; they resume
before the reply and subsequent GPU preparation/execution. No guest CPU hold
extends across GPU completion.

The prototype is off by default. `OPGPU_WRITE_TRACKING=check` keeps the byte
oracle authoritative; `1` or `on` enables reuse. The separate private QEMU
control channel does not change v1 DIRTY semantics. Unknown coverage remains
`None`, with faithful refresh.

## 1. Evidence, scope and budget

**READ** means inspected source at the base above. `FB:` means the read-only
FreeBSD checkout at `03d26200a599dfab5dfe4a1b5f1d2356d6210ef7`, relative to
`sys/`. `Q:` means the read-only `qemu-src-arm64` checkout at
`4fc49f46dc95d4a27de2509e7fceb2931e91faeb` (v11.1.2). These are the pins in
`tools/pins:11-23`; neither pins nor upstream checkouts were changed.
**REPORTED** means the owner's current measurements, not a new measurement in
S34. **ASSUMED** marks estimates and implementation feasibility still to test.
Sections 1–3 preserve phase-1 source evidence. Section 4 describes the current
phase-3 prototype. Section 7 records the supervisor's first live phase-2 results
and phase-3 expectations; no phase-3 VM/GPU measurement was performed here.

The requested `bd show` commands failed against the authoritative shared DB:
`openat LOCK: operation not permitted`, with a preceding workspace-gate
permission error. Both beads were subsequently read with `bd --readonly
--sandbox` against an isolated copy under `/private/tmp/s34/beads-read-copy`.
That copy is evidence only; it is not used for issue updates or synchronization.

- `op-1y2.3`: hypothesis was a guest walker costing 1-3 ms per submit on KVM,
  cheaper than comparison on the Mac; time box **four working days**. Its
  original Mac-TCG estimate is obsolete for arm64/HVF. Phase 1 does not close
  the spike or establish that hypothesis.
- `op-1y2.15.7` is closed for **F1/F1b imported-mirror selection
  certification**, not for complete live dirty generations. The matching note
  [t8-adr019-f1.md](t8-adr019-f1.md):14-23 certifies resident imported layout;
  it does not prove texture contents unchanged.
- [ADR-019](../adr/ADR-019-gpu-resident-async-rendering.md):61-64 requires
  dirty generations with faithful refresh where writer coverage is incomplete;
  :81-83 anticipates negotiated v2 dirty epochs. Decisions 4 and 8 do not grant
  permission for missed writes in this spike.
- The earlier steps matter: [t8-adr019-ab.md](t8-adr019-ab.md),
  [t8-adr019-c.md](t8-adr019-c.md), [t8-adr019-d.md](t8-adr019-d.md):14-27,
  and [t8-adr019-e1.md](t8-adr019-e1.md):14-25 establish imported memory,
  asynchronous ownership, ordered CP outputs and resident-image aliases.
  Dirty tracking must preserve these dependencies and fault-prefix rules.

**REPORTED current motivation:** approximately 7.9 ms GPU texture uploads, 16
image version misses per title submit; six same-surface attachment reloads;
approximately 1 ms mirror refresh. The parked `op-1y2.15.22` experiment reports
`reload_rejected=no_serialized_writes`; its notes also record an HTILE alias
validation review failure. `op-1y2.15.27` records r272's 7.87 ms texture upload
cost. The owner's round-2 texture snapshot comparison cost approximately 10 ms
CPU per submit, exceeding the GPU work saved. These are different buckets,
not independently additive guaranteed savings.

At approximately 30 ms for the title submit, the relevant target is the **whole
frame below 33.3 ms** for every other 60 Hz vblank. Compositor work, guest work,
queue delay and pacing still count. Saving 1 ms of mirror refresh alone cannot
justify a 1-3 ms tracking scheme; avoiding texture and attachment GPU work is
the reason to investigate it. No 30 fps prediction follows from title-submit
time alone.

## 2. What memory is exported, and who can write it

The backend does not run in the translated title's address space.
`gc_exec.c:281-370` under `kernel/sys/compat/orbis/dev/gc/` walks GPU-visible
VM metadata, materializes COW, faults an object through a temporary kernel
alias, retains `vm_page_t` holds and removes writable user PTEs on first export.
The temporary alias is removed at :360. `gc_publish_plan`, :565-613, coalesces
physical runs and emits MAPs with **backing 0 and GPA offsets**, :584-595.
Neither holding a page nor `gpu_busy` makes its bytes immutable. The latter
protects export/mapping ownership, not ordinary CPU stores (:579-580).

Direct memory uses shared mappings (`sce_dmem.c:1112-1117`) of `OBJT_PHYS`
objects (:1176-1203); `FB:vm/vm_object.c:417-418` marks them unmanaged. An object
may have several user VAs and contexts. Flexible/private memory has additional
COW and replacement cases; `gc_object`, :197-242, explicitly resolves them.
Partial export splitting and revocation are :422-515. Guest ATTR changes can
therefore be represented by revoking/re-exporting MAPs, rather than assuming
every CPU protection change emits wire ATTR. The backend handles all three
MAP/UNMAP/ATTR controls in `graphics/runtime/src/dump.rs:606-638`.

| Writer / change | Can occur between submits? | What the backend already knows | Missing proof |
|---|---|---|---|
| Translated title stores: compiled blocks, interpreter, atomics, vector/string stores, translator helpers | Yes; translated instructions ultimately issue arm64 guest CPU stores | Fresh imported RAM is visible; copied snapshots are compared/refreshed | No live store notification or exact generation from `RamBacking` |
| Other title threads, native guest code, another process sharing the physical page, fork/shared aliases | Yes | MAP metadata can resolve exported aliases by backing and offset | Stores through an unexported user VA do not emit a MAP or DIRTY event |
| Guest kernel copyout, read/recv results, ioctl outputs, zeroing/copying, pager/COW initialization | Yes | Mapping identity changes may revoke exports; ordinary data writes do not | Copyout through a user VA and writes through temporary aliases or the direct map are different paths; scanning one user pmap sees only the former |
| Guest device DMA / emulated device writes | Yes when a destination overlaps exported RAM | CP DMA below is observed; unrelated device DMA is not | DMA need not change any guest stage-1 PTE; QEMU DMA can bypass CPU stage-2 protection too |
| Host CPU CP writes: WRITE_DATA, DMA_DATA, label/EOP stores; host attachment publication | Yes, including inside a submit | Executor knows physical destinations and ordering; `Backing::write` / `write_release` are seams | `RamBacking` does not advance versions, and direct imported GPU stores bypass these functions |
| Host GPU writes: CP dispatches, attachment tile/readback/publication, shader/general buffer outputs | Yes | Recorded pending outputs, overlap barriers, tickets and completion know where/when writes may happen | Every destination must participate in generation invalidation, including cancellation and partial faults |
| Display worker, vhost queue/response stores, other host backend/device mappings | Yes | Display stores and transport rings are owned code paths | Some writes use raw pointers; they are not all `Backing::write` calls |
| MAP replacement, COW, unmap/remap, object/page recycling, SET_MEM_TABLE replacement, reset | These change identity even without a data store | Existing mapping and import invalidation | Old numeric GPA/version must never certify a new allocation or memory table |

READ backend seams: `graphics/runtime/src/vhost.rs:53-138` (`RamBacking`);
`executor.rs:1030-1046` (label publication and physical overlap);
`executor.rs:572-593` (direct-store capability, including IB-root restrictions);
`draw_backing.rs:29-39,81-107,138-143` (pending-output read barrier and baseline
check). `graphics/transport/vhost/src/mem.rs:128-180` writes host RAM directly;
`virtq.rs:103-115,181-190` writes ring words through raw pointers. These host
writes set no guest stage-1 dirty bit and cause no guest CPU HVF exit.

**ASSUMED / must inventory in phase 2:** the exact devices, external RAM
mappers and writable DMA mappings in the live VM. No passthrough or physical
DMA absence is inferred merely because this is a Mac. Unknown writers disable
certification; a quiet title-screen trace is not a coverage argument.

## 3. Candidate mechanisms on arm64/HVF

### 3.1 Guest page-table walker: not the old amd64 PG_M walker

[S33 section 3.5](s33-gpu-resident.md#35-cs-c-async-plus-sensors-owner-decision-2026-11-04)
(:336-399) already explains why managed-page pv-list helpers fail on direct
memory. Its proposed PG_A/PG_M walk and invalidation estimates were for amd64
KVM/TCG. They cannot be transferred to arm64 unchanged.

READ `FB:arm64/arm64/pmap.c`:

- :293-301: `ATTR_SW_DBM` aliases the architectural DBM bit and **may only be
  set on managed mappings**. DBM means writable/dirty-manageable, not a dirty
  event bit. Managed stage-1 dirtiness is DBM set **and AP read-only clear**
  (`pmap_pte_dirty`, :919-930).
- :5432-5471: `pmap_enter` initially sets AF; it adds `ATTR_SW_MANAGED` and
  `ATTR_SW_DBM` only when `VPO_UNMANAGED` is clear. Thus an ordinary writable
  direct-memory PTE is not a clean managed PTE waiting for a DBM transition.
  A scan cannot distinguish zero stores from a million stores to that PTE.
- :1676-1685,1715-1740: hardware dirty management is enabled only if advertised
  and not affected by an erratum. `FB:arm64/arm64/locore.S:1061-1062` enables
  hardware AF management conditionally. **ASSUMED:** actual guest-advertised
  HAFDBS and TCR.HA/HD values; query them rather than infer them from the host
  CPU. Without hardware DBM, managed write faults update AP in software
  (`pmap_fault`, :9493-9509).
- :7918-7999: `pmap_clear_modify` requires managed, busied pages, follows pv
  lists and re-arms AP read-only with TLB invalidation. It is not an API for
  OBJT_PHYS. :5645-5647 even asserts that an unmanaged existing PTE has AF set.

**AF is an access sensor, not a write sensor.** After correct re-arming it
could conservatively mark *all accesses* dirty, causing read-only textures to
be invalidated every frame. Clearing AF on unmanaged mappings also needs an
audit of pmap invariants and its access-fault path (:9477-9491). It still misses
other user aliases and the kernel direct map. Absent PTEs, new PTE population,
promotion/demotion and object replacement need conservative invalidation.

To use hardware DBM on direct memory would require explicit new unmanaged-PTE
support, not just turning on TCR.HD or setting the existing software bit.
Forcing that bit changes FreeBSD fault semantics and violates its documented
invariant. Such upstream pmap work is outside the selected prototype.

**Cost:** 3 GiB / 4 KiB = 786,432 PTEs, at least 6 MiB of leaf entries per
complete scan before page-table lookup, locking and aliases. At an **ASSUMED**
10 ns/PTE this alone is 7.9 ms; 1-3 ms implies approximately 1.3-3.8 ns/PTE,
before invalidation. A contiguous leaf-array microbenchmark is not the walker.
For 64 MiB the corresponding count is 16,384 PTEs (128 KiB of entries).

READ arm64 invalidation :2017-2042 loops at the specified stride with
`dsb`/`tlbi`/`isb`; :2093-2111 implements whole-ASID invalidation. One function
call per export is **not one TLB operation**. S33's amd64 16 MiB cutoff is not
the arm64 rule. Costs include remote vCPU participation, stage-2 handling and
subsequent TLB refill. Atomic PTE updates, complete TLBI and ordering against
concurrent writers are required; clearing/re-protecting after a scan without
quiescing writers leaves a lost-write window. All timings here are ASSUMED,
not evidence for the original 1-3 ms hypothesis.

### 3.2 Guest write-protect plus first-write fault

This can observe stores on unmanaged pages without DBM if a tracker owns the
fault path. Preserve logical CPU permissions, protect the actual PTE, record
physical dirtiness **before** restoring write permission, then retry. Re-arm
after draining writers and completing TLB invalidations. Cost is roughly
`protected pages + changed-page faults + invalidation/refill`, rather than
bytes compared. **ASSUMED** 1-10 microseconds per guest fault gives 0.1-1 ms
for 100 pages and 10-100 ms for 10,000 pages, plus re-arming.

It must guard every writable user alias and every new mapping/fork/COW path.
Protecting one VA with mprotect does not protect the same GPA elsewhere.
Ordinary VM fault handling must not quietly remap a logically writable page
and bypass the tracker. Copyout through protected user VAs can fault; direct
map stores, writable temporary mappings and DMA still escape. Enumerating
unmanaged aliases requires a new registry because pv lists do not supply it
(:5660-5671). Holding writes while GPU reads remain pending also needs a
deadlock policy. This is substantially more than an orbis.ko-only PTE scanner.

### 3.3 x86jit write barrier: an embedder request, not work in this repository

The reference seam is read-only unemups4
`crates/cpu/src/dirty.rs:1-20,31-42`: `watch_range`, `unwatch_range`,
`take_dirty_ranges`, including JIT-inlined stores. Its
`crates/cpu/tests/dirty_source.rs:51-87` forces JIT execution to avoid a false
interpreter-only success. `crates/gnm/src/engine.rs:57-63` captures dirtiness
at enqueue, explicitly warning against attributing later stores to an older
queued submit. These are references, not ported code or proof of XI coverage.

At the reference 4 KiB granularity, a barrier tests the watched state and marks
the written page(s). It needs cross-page and vector stores, REP/helper paths,
atomics and interpreter stores; a one-bit non-atomic drain can lose a racing
write. The cost is paid on **stores**, including hot stores within already
dirty pages unless optimized, rather than on PTEs. No Mac cycle cost has been
measured here. The reference's `backlog/docs/status.md:231` itself identifies
a write-barrier hot spot in gameplay; a cheap-looking bitmap is not free.

An XI request would need per-physical-page alias identity or kernel alias
translation, watch registration before publication, ordered snapshot/drain,
and kernel/DMA writer participation. A generation bumped only on syscall
return can arrive too late for an overlapping backend read. Separate
process/translator instances also need aggregation. Full coverage is not
established by ADR-019:32-34. **Do not edit the x86jit repository in phase 2.**

### 3.4 Host tracking: mapping protection versus guest-physical protection

`mprotect` on the backend's imported host VA cannot intercept guest CPU writes
through QEMU/HVF's different mapping. It also cannot intercept another host
process's mapping or a device's writes. Protecting QEMU's host VA is not a
documented substitute for controlling guest stage-2 permissions. It may fault
QEMU's own accesses while leaving hardware accesses outside that fault path.

There is a useful correction to the premise "HVF has no dirty logging": there
is no native HVF dirty-bitmap API being relied on, but **the pinned QEMU already
implements software dirty logging for HVF**:

- `Q:accel/hvf/hvf-all.c:63-89` calls `hv_vm_protect` to remove/restore guest
  physical write permission; :138-167 implements log start/stop/clear;
  :182-189 registers those listener hooks.
- `Q:target/arm/hvf/hvf.c:2473-2493` handles a guest CPU write exit to RAM,
  marks the range dirty, unprotects a host-page-sized IPA range and retries
  the instruction. It catches title, other-process and **guest kernel** stores
  regardless of their stage-1 aliases. This works without unmanaged DBM.
- Apple's [memory-management documentation](https://developer.apple.com/documentation/hypervisor/memory-management)
  and [hv_vm_protect documentation](https://developer.apple.com/documentation/hypervisor/hv_vm_protect(_:_:_:))
  document the guest-physical protection boundary and alignment requirements.
  They do not document a dirty-log service or trapping writes from host GPUs.

**Granularity:** QEMU uses `qemu_real_host_page_size()`, not the guest/title
page size. **ASSUMED** 16 KiB on this Mac; measure it. A trap unprotecting 16
KiB must dirty all four constituent 4 KiB guest pages. Marking only the faulting
4 KiB page would miss later stores to its neighbors. Host stores remain outside
the HVF fault path. QEMU normally marks mapped DMA writes at **unmap**, not
before mutation (`Q:system/physmem.c:3705-3766,3769-3797`). That is useful for
migration but insufficient for a live clean-version promise during DMA.

The existing exit path passes `xlat` and `page_size` to
`memory_region_set_dirty`, while explicitly aligning `ipa_page` for unprotect.
Do not assume that call already provides the required subpage coverage: the
private tracker must round the fault IPA down, translate that complete group
through the current RAM topology, and mark every constituent page. Test a fault
near the end of a group followed by a store near its beginning. Split/holey RAM
groups that cannot be protected and attributed completely are ineligible.

This option requires a small QEMU integration, not just a backend mprotect.
Existing whole-RAM migration logging can price fault overhead diagnostically;
do not enable it permanently over all guest RAM or consume another client's
bitmap. The proposed tracker owns its bitmap and protects only subscribed
host-page groups. No selective tracker or opgpu feed existed at the phase-1 base.

### 3.5 Hybrid / capability generations

Register only physical ranges represented by reusable textures, reload
candidates and copied mirror pieces. New subscriptions start dirty. Unsubscribe
only after GPU owners retire. Mapping/allocation handoff bumps **identity**;
subsequent stores require a write tracker. Ordinary stores need not revisit the
kernel, so handoff generations alone do not prove freshness. Bumping every
CPU-writable range every submit is correct but eliminates the desired reuse.

A hybrid can use exact generations for a proved subset and `None` everywhere
else. DMA-exposed ranges, untracked external mappers, unsupported memory types
and incomplete alias coverage must stay on the faithful path. Do not promote
a subset to full coverage based on which writers happened to occur in Celeste.
This subscription/fallback policy is part of the selected host design.

## 4. Implemented prototype and correctness argument

### 4.1 Ingress order and the hardware contract

1. Runtime resolves each cache range through checked MAP translation to backing
   0 GPA spans. Generation queries subscribe complete host protection granules.
   A new subscription returns `None` until its first successful harvest.
2. `Runtime::submit` calls `Backing::submit_ingress` before acquiring root IBs
   or preparing resources. Live `RamBacking` validates backing identity and
   assigns a monotone ingress number to this worker's submit. It sends no
   request until a generation/revision/history query needs an existing cache
   subscription. No subscription or no ledger consumer means zero harvests.
   One harvest covers all already admitted ingresses. A later ingress in another
   lane cannot force the older submit to harvest twice. Post-ingress stores may
   be included by this delayed harvest; they are permitted racing stores.
3. QEMU's main loop owns BQL. It checks RAM injectivity and permitted external
   devices, then scans through the subscription word watermark. It remembers
   which granules have already been protected. The common HVF arbiter keeps
   clean granules protected. Only dirty or newly subscribed granules need
   protection changes. If none need re-arming, no vCPU rendezvous or dirty-bit
   RMW occurs; any bit arriving after the scan remains live for the next harvest.
4. When re-arming is needed, QEMU calls `pause_all_vcpus`, rechecks qualification
   and dirty/new bits after the rendezvous, then **write-protects before clearing**
   only those bits (`s34_take`). Adjacent bits within a word use one protection
   call. Fault handlers cannot execute between protection and clear: all vCPUs
   have exited and BQL is held. A queued fault either precedes this barrier or
   runs after clear; its retried store must set a dirty bit before becoming visible.
5. Re-mark every active writable DMA or MemoryRegionCache lease before replying.
   Resume vCPUs, if stopped, **before sending the completion doorbell**. The
   backend folds the result into its cumulative physical version ledger.
6. A store after re-protection marks the complete host granule before restoring
   write access. Such a racing store may miss the current submit, but either
   its live bit immediately revokes reuse or a later harvest advances its version.
   No guest writer waits for GPU completion.

Proof for an ordered guest store: a store completed before submit ingress
cannot be waiting behind the new protection. If its page was writable, an
older fault already set its dirty bit; re-protection prevents later unlogged
stores before clear. If it was protected, the first-write exit sets its bit
before the store can finish. A required re-arm barrier joins those exits. An already clean/protected page
needs no new mapping operation; a completed store cannot leave it clean because
the first-write handler marks before granting write permission. Therefore the
harvest or a still-live bit revokes every affected proof before cached reuse. A store racing after this boundary either
faults after clear, or belongs to an accounted DMA/backend writer, and changes
a later harvest/version. Equal versions across any number of harvests imply
that none of the copy's granules was dirty in any of them.

**HVF evidence and limitation.** Apple's
[hv_vm_protect documentation](https://developer.apple.com/documentation/hypervisor/hv_vm_protect(_:_:_:))
specifies changing guest-physical permissions, page alignment and successful
return; it does **not** specify when running vCPUs lose cached permissions.
Its [vCPU exit API](https://developer.apple.com/documentation/hypervisor/hv_vcpus_exit(_:_:))
forces the supplied vCPUs to exit. We do not claim that `hv_vm_protect` alone
is a live shootdown barrier. QEMU's `pause_all_vcpus` (`system/cpus.c`) kicks
and waits for every vCPU to report stopped. The pinned ARM HVF loop drops BQL
only around `hv_vcpu_run` and reacquires it before handling exits
(`target/arm/hvf/hvf.c`). Protection and clear run after that rendezvous,
before the next `hv_vcpu_run`. This relies on HVF honoring successful mapping
permission changes on subsequent entry, the same basic contract its existing
software dirty logger requires. Real two-vCPU fault/re-arm qualification is
still the supervisor's VM test; the host model does not establish Apple HVF
hardware behavior. An ingress barrier has a measurable cost, without holding
CPUs across a frame's backend/GPU work. Phase 3 skips it for empty re-arm sets;
it does not infer a stronger live shootdown guarantee from these APIs. Source
checks on this pin: `system/cpus.c:632–684`, `target/arm/hvf/hvf.c:2683–2688`.
The Apple documentation was rechecked during phase 3, including its Markdown
API pages; neither specifies stale-permission completion on running vCPUs.

### 4.2 P1 alias gate and P2 protection arbiter

The HVF memory listener records every RAM section's GPA extent, host pointer
extent, RAMBlock offset, and (for file RAM) `fstat` device/inode plus
`qemu_ram_get_fd_offset + section offset`. Every pair must have disjoint GPA,
host-byte and same-file-byte extents. This detects both a second GPA exposing
one RAMBlock and distinct RAMBlocks mapping the same file bytes through
different host pointers. Disjoint portions of one file are accepted.
QEMU-allocated anonymous RAM is a distinct host allocation; externally supplied
anonymous pointers (`RAM_PREALLOC`) and failed file identities are rejected.
Unaligned/out-of-aperture sections, uncovered or read-only/ROM subscriptions
and **any RAM topology change after first harvest** revoke qualification.
The tracker freezes its section array after qualification; revocation prevents
stale region pointers from being traversed or re-protected. Rejection reports
`S34 unknown: ...`; the backend returns unknown for the rest of that session.
This is an enforced runtime gate, not an assertion that every possible QEMU
machine topology is injective. The supervisor must observe a qualified run
on the actual `virt` configuration before claiming the gate passed there.

All paths restoring HVF write permissions use `hvf_unprotect_dirty_range` as
the single arbiter. It leaves a privately subscribed clean granule read-only,
even when ordinary migration/VGA `log_stop` requests write permission. A
private fault marks its granule dirty before the arbiter can allow writes.
Ordinary log start/clear may conservatively add protection; faults still mark
the ordinary bitmap when enabled. Private harvest never clears ordinary bits.
Region re-add revokes private proofs before a later submit can reuse them.
With no `OPGPU_TRACK_FILE`, normal unprotect keeps its original single call.

### 4.3 Physical ledger and writers

`graphics/transport/vhost/src/write_ledger.rs` assigns a process-global ordered
counter to changed granules, with a bounded change history. A range's maximum
is an exact change token because **every later mutation gets a counter larger
than all earlier counters**, unlike a maximum of independent page counters.
Tokens persist across empty harvests. New subscriptions, changed memory-table
file identities, malformed/failed replies and topology revocation return
unknown. Exhaustion aborts rather than reusing a token.

Writer coverage in the supported Mac configuration:

- Guest title, guest kernel, direct-map, other-process and stage-1 aliases all
  cross HVF's physical protection. The logger marks the entire actual host
  granule; it does not assume a 4 KiB guest granule.
- QEMU software writes feed the private bitmap from
  `physical_memory_set_dirty_range`, **before** its ordinary-mask early return.
  This covers checked address-space writes and dirty-on-unmap publication.
- `address_space_map(..., is_write=true)` registers the complete direct RAM
  mapping before handing out its pointer. Until matching unmap, every harvest
  re-dirties that lease's granules. Live dirty bits make generation unknown;
  an asynchronous writer cannot become clean merely because a bit was cleared.
  Unmap marks writes before dropping the lease. Writable `MemoryRegionCache`
  mappings now use the same lease, registered before `address_space_cache_init`
  returns and removed with final dirty marking before cache destruction. Virtio
  scalar stores therefore remain unknown even if the post-store
  `address_space_cache_invalidate` callback is delayed. Read-only caches and
  non-direct/bounce mappings do not acquire these leases. Bounce buffers reach
  guest RAM through the ordinary accounted write path. No device writer is
  drained or held through backend execution.
- Backend `GuestRam::write`, release scalars and queue-ring writes hold the
  ledger mutex through mutation/publication, bumping subscribed physical
  versions before and after the store. A guest observing a release and issuing
  a submit cannot overtake this accounting. CP writes, materialized render
  targets and display/completion stores use these paths.
- Direct imported GPU destinations remain enabled in `on`. Before recording
  publication the runtime leases checked physical spans in the ledger. Color,
  independent Z/S/HTILE planes, and deferred held-depth destinations are covered.
  Leases survive sealed/eager intervals. Range generations return unknown while
  any overlapping GPU lease remains pending; aggregate revision/history returns
  unknown while any GPU write is pending. After a successful Vulkan fence/join,
  completion advances all subscribed written granules before removing leases,
  restoring freshness proofs or releasing guest labels/events. Synchronous
  retained-surface publication uses the same sequence. CP WRITE_DATA, DMA, EOP,
  host readback/publication and queue/completion stores already use the host
  write guards. Pending/in-flight/HTILE, alias, valid-prefix and root-IB capability
  checks remain authoritative. An unconfirmed completion deliberately leaves
  the destination unknown for the session, never a falsely clean token.
- QOM and network checks reject additional vhost-user, VFIO and vhost-vDPA
  devices; at most one `vhost-user-test-device` is allowed. Qualification is for
  the standard Mac HVF configuration (QEMU virtio block/net plus opgpu), with
  no unregistered process mapping RAM files, custom device raw writers, debugger
  memory injection or external DMA. Such extensions require writer accounting
  and qualification, not a claim that a bitmap covers arbitrary host code.

### 4.4 Private transport and cache consumers

QEMU creates a new `OPGPU_TRACK_FILE` with mode 0600 and `O_EXCL`, plus
`OPGPU_TRACK_FILE.sock`. One backend connection per VM is permitted. Failure
or reconnect revokes the session; use a fresh path and restart both processes.
The backend validates magic, file size, granule, aperture and reply status,
with a five-second socket timeout. No QMP parsing, guest protocol change,
extra daemon or per-submit JSON allocation is involved.

The native little-endian experimental ABI has a 4096-byte header followed by
three 524288-byte bitmaps (subscriptions, result, live dirty). It covers
`2^22` host granules: 64 GiB with a 16 KiB host granule. Header u64 words are
phase-3 magic `0x533334545241434c`, granule, capacity, status (2 initializing, 1
qualified, 0 unknown), harvest counter, last harvest microseconds, last dirty
count, cumulative first-write faults. Words 8/9 record last re-armed granules
and barrier use. Word 10 is the backend's monotone subscription word watermark.
The new magic rejects mismatched phase-2/phase-3 binaries. Client atomically ORs subscriptions;
QEMU owns result/live dirty. A synchronous request byte `1` and identical reply
complete a harvest. Socket ordering plus atomic bitmap operations delimit
ownership. There is no retransmission; timeout is terminal unknown.

- Texture physical-span tokens feed the existing native texture identity key.
  Equal tokens retain `TextureData` and its Vulkan image ID, avoiding snapshot,
  detile and image upload. Vulkan counts `write_tracking_image_hits`; existing
  native generation hits and upload-byte statistics show the actual savings.
- Retained attachment `Check` first compares the LOAD baseline byte-for-byte.
  Only that successful comparison establishes its initial token proof. Later
  equal tokens skip comparison; capturing a token only at park time would
  incorrectly bless CPU changes since LOAD. MAP spans and in-flight publication
  preflight still run; the existing HTILE/overlap checks are preserved.
- Copied mirror pieces use the same tokens and bounded physical change log.
  Revision/history shortcuts also test all subscribed live dirty words; a late
  device callback cannot hide behind an unchanged ledger clock. Only dirty pieces
  are refreshed. Imported mirrors retain existing layout
  certification; imported memory is already read directly by the GPU.

Subscriptions accumulate for the VM's lifetime in this bounded prototype;
there is no retirement/unsubscribe protocol. This may increase long-run fault
cost and must be measured. It cannot make a clean token falsely succeed.

### 4.5 Check mode

`OPGPU_WRITE_TRACKING=check` makes reuse predictions but follows the old
checked byte comparison/conversion/upload decision. Imported reads are disabled
for this arm so texture/mirror snapshots exist as an oracle. Clean texture,
mirror and attachment predictions are compared against their retained bytes.
Every clean-but-different result is reported. `s34_missed_write` counts one
whose physical token remains clean after comparison. If the live first-write
bitmap or ledger changed during the comparison, `s34_racing_difference` reports
it separately: a concurrent writer is compatible with the hardware contract.
It is a diagnostic classification, not proof that any particular lost-write
bug is absent. Require **both counters zero in synchronized authored suites**;
any unexplained difference blocks qualification. Comparison always determines
the check arm's output. Dirty-with-equal-bytes is a permitted false positive.
Check cost and import-policy differences exclude this arm from speed claims.
Revision and history APIs now return identical predictions in `on` and `check`.
The mirror computes the aggregate shortcut's candidate set first, then check
walks every copied piece for its byte oracle, including pieces `on` would skip
without asking for a range generation. An injected broken revision and an
injected incomplete change history are both diagnosed by the regression test,
even when their individual range generation is unknown.

## 5. Validation and supervisor measurement plan

The QEMU patch and reproducible scripts live under `tests/experiments/s34/`.
Build only the isolated `/private/tmp/s34/qemu-src` copy; the shared checkout,
FreeBSD, pins, build patches, SPEC, ADRs and architecture remain untouched.
`/private/tmp/s34/handoff3.md` records current artifact paths and build results.

Host checks cover ordered ledger changes, new subscriptions, backend writes,
bounded history and invalidation. `test-core.c` tests the protect-before-clear
primitive. `test-qemu.py` compiles **the actual patched tracker and ordinary
log/arbiter function bodies** against a host model and exercises same-RAMBlock
aliases, different RAMBlocks with identical file bytes, disjoint file offsets,
DMA between protect and clear, a queued CPU first-write exit, persistent DMA
leases, log start/stop/clear, unsupported external devices and region re-add.
The socket-pair/shared-file client test checks new subscription, dirty result,
live dirty revocation and invalid status. Binding a new Unix listener is denied
in this sandbox, so the host test injects a socket pair into the same client.
These are host tests, not hardware or real-vCPU measurements.

Phase-3 validation on 2026-11-14: QEMU v11.1.2 rebuilt and signed in isolation;
transport host tests **38 passed, 1 ignored**; runtime host tests **323 passed,
18 ignored**;
resident-focused tests **11 passed in `on` and 11 in `check`**; C primitive and
actual-QEMU host models and standalone ledger tests passed. The optimized
backend is `/private/tmp/s34/opgpu-s34`. Its authored synthetic no-draw replay
completed with six labels and zero faults. The patch passes apply-check against
the shared checkout; whitespace and script syntax checks passed. No VM or GPU
measurement was run. The bead append fails with `openat LOCK: operation not
permitted`; the supervisor must apply its summary to the authoritative bead.

Supervisor qualification runs authored synchronized writes through two guest
VAs, two GPAs (negative alias gate), native kernel/direct-map writers and two
vCPUs. Include cross-granule, neighbor 4 KiB, same-value and write-restore
stores; CP writes, attachment/HTILE aliases, mirror updates, release labels,
map replacement and persistent DMA. Force a store after re-protect and verify
that a later harvest sees it. Run public GPU differential suites in check mode
before private VM measurements. No Sony bytes enter repository artifacts.

Then run matched alternating arms with fresh VM/backend sessions and paths:

| Arm | Backend | QEMU tracking channel | Interpretation |
|---|---|---|---|
| Normal | switch unset | unset | Current faithful behavior and overlap |
| Check | `check` | enabled | Oracle/correctness; exclude from speed comparison |
| On | `on` or `1` | enabled | Ingress logging plus cache reuse |

Hold workload, imported-read policy where applicable, frame limits, backend
mode, CPU count and presentation constant. Retained-image reuse requires the
same `OPGPU_MODE=resident` setting in all comparison arms; the tracking switch
alone does not change renderer mode. Use at least six alternating repetitions
if the remaining spike budget permits. Report median and tails for whole-frame
flip intervals, submit latency, missed vblanks, GPU timestamps, texture uploads
and conversions, retained LOAD/reload counts, mirror refresh/upload bytes,
subscribed/dirty granules, first-write fault deltas, harvest round-trip and
QEMU harvest time. Count unqualified/unknown runs explicitly. Warm subscriptions
and caches before the measured window; cold start is also reported separately.

Phase-3 live costs remain **unmeasured**. The previous prototype averaged 576 us
per harvest and re-protected all 18,033 subscribed granules every submit. The
current path scans only through the subscription watermark, re-protects only
dirty/new granules, skips clean-word atomic RMWs, and skips the vCPU rendezvous
when no page needs re-arming. It harvests only on a submit's first ledger query,
with concurrent admitted submits able to share a harvest. A cold subscription
still incurs qualification/protection work.

`phase=submit` now includes `s34_harvests`, `s34_harvest_us` (total QEMU time
charged to that submit) and `s34_roundtrip_us` (socket plus ledger time). Zero is
reported for a skipped harvest. Per-harvest records include re-armed granules,
barrier use, unique pending GPU granules and cumulative GPU completion granules.
A concurrent submit can benefit from another lane's harvest; costs are charged
to the worker that actually requests it. Compare both per-context distributions
and totals over all submits, including skipped ones. Use grep-selected metadata
with `tests/experiments/s34/summarize-harvest.py`; no guest RAM is read.

## 6. Outcome boundary and proposed amendments

This is a spike prototype and measurement candidate, not qualified target
code or a production v2 protocol. Supervisor VM/GPU measurements and actual
machine injectivity/HVF checks remain required. No bead is closed here.
Proposed ADR-019 amendment: define generations relative to submit ingress,
with all earlier ordered stores visible, concurrent CPU/GPU races allowed,
physical alias identity, shared protection ownership and complete writer
accounting. A negotiated production feed needs session/table identities,
coverage, bounded subscriptions and reset semantics; absent v1 DIRTY remains
unknown. No SPEC/ADR/architecture edits were made.

If any synchronized check misses a write, coverage is incomplete, or whole-frame
cost regresses, retain unknown generations and faithful refresh. Further work
could reduce subscription lifetime, batch protection across bitmap words, or
use a documented lighter HVF shootdown boundary. An XI barrier request remains
separately scoped; the x86jit repository is unchanged. Incomplete hardware
qualification within the time box is inconclusive, not a successful result.

## 7. Phase-3 result and supervisor expectations

**REPORTED phase-2 live results (owner, Celeste title, m9a-dev-30):** check r279
completed 13,261 boot/menu harvests before an unrelated recovery-dialog login
flake; on r280 completed 18,702 harvests including title. Both diagnostic totals
were zero. Tracker qualified, 16 KiB granules, 18,033 subscribed, about 0.9 dirty
per harvest. Title context 3: 24,241 tracking image hits versus 4,727 updated
images, zero mirror refreshed bytes. Reuse works, but performance failed:
10.90 fps, title execute 68.6 ms versus tracking-off r281's 32.4 ms. The forced
host-publication fallback cost about 15.72 ms CPU writeback per title submit;
QEMU harvest averaged 576 us, max 1.5 ms. These are owner measurements of the
previous binaries, not measurements of phase 3.

Phase 3 removes that fallback and accounts direct destinations at ordered GPU
completion, fixes both review2 P2s, and reduces harvest work as described above.
The actual-QEMU host model tests empty harvests, one-page re-arm, a late DMA bit
on the no-barrier path, cached writable device pointer publication before its
invalidation callback, persistent DMA, alias gates and ordinary logging ownership.
The shared-file/socket-pair Rust test covers lazy/coalesced harvests, pending GPU
writes and revision/history revocation by live bits. The ledger tests overlapping
GPU writes, subscription during a pending write and completion versions. The
mirror regression deliberately injects two wrong aggregate proofs and requires
check to diagnose both while its byte oracle preserves correct output. Color
and depth reloads likewise include the aggregate revision shortcut in the
prediction and still run their byte oracle in check mode.

Run fresh **check, on, normal** sessions using both rebuilt binaries and the same
resident renderer, image, title-screen window, frame limits and harness settings.
Do not reuse a phase-2 tracker file. Require status 1 and both diagnostic counters
zero in the synchronized suites and investigate any live difference. Check still
disables imported reads for a byte oracle and is excluded from speed comparison;
the supervisor's public GPU differential tests exercise direct publication too.
For on versus normal, alternate at least six pairs if budget permits and include
all contexts in whole-frame/vblank pacing, not only title execute time.

**ASSUMED targets, not phase-3 results:** the specific
`s34_accounted_publication_required` fallback should disappear; CPU writeback
should return near the normal-arm baseline instead of 15.72 ms. Warm re-arm count
should follow dirty/new granules, rather than 18,033 subscriptions. Non-consumer
submits should report zero harvests; empty re-arm sets should show no barrier.
Aim for less than 200 us QEMU harvest per measured submit on average (including
skips), versus the prior 576 us per harvest. Title execute should first recover
toward normal's 32.4 ms; a useful speed win requires beating normal in matched
whole-frame timing. 68.6 minus the known 15.72 ms penalty is still 52.88 ms, so
removing CPU writeback alone does not promise recovery: queue-idle/wait/other
and publication preparation must also fall. No new fps or submit result can be
claimed before the supervisor's three-arm run.


## 8. Phase-4 refresh regression and remaining resident P1

These are **READ metadata from the supervisor's phase-3 runs**, not new VM
measurements. Only grep-selected backend log lines under
`/Volumes/Dane/orbkit-dev/private/s32/m9a-dev-30/runs/` were consumed. The new
`tests/experiments/s34/analyze-refresh.py` reads such lines on stdin and reports
per-context draw distributions and the last 100 samples of each draw count.
It never opens guest artifacts. Derived reports are in
`/private/tmp/s34/phase4-m9a-*.json`.

### 8.1 Faithful tracking rebuilds imported layout, not dirty payload

For the last 100 22-draw ctx3 submits:

| Metadata (mean per submit) | on r283 | normal r284 |
| --- | ---: | ---: |
| Execute, us | 198,823.06 | 31,843.24 |
| Mirror refresh, us | 153,282.26 | 144.47 |
| Vertex mirror preparation, us | 153,247.16 | 115.24 |
| Mirror payload refreshed, bytes | 0 | 0 |
| Mirror uploaded, bytes | 13,109,190.16 | 0 |
| Mirror rebuilds, all `missing` | 2 | 0 |
| Residency entries | 68,975.10 | 0 |
| Residency/refresh walk pieces | 122,820.09 | 0 |
| Imported layout pieces reused | 11,205.32 | 127,318.43 |

The r283 final aggregate reports 1,401 rebuilds, 1,399 missing; r284 reports
four rebuilds, two missing. Every payload refresh counter is zero. Thus the
blow-up is not a 150 ms dirty-byte refresh, subscription churn, history overflow,
or repeated unknown generations forcing copied-page uploads: there are no copied
payload pages in these submits. The expensive ranges are the selected imported
shader read-set/attachment ranges, whose lost mirror forces translation metadata
and BDA residency reconstruction. The last r283 title submit selected normalized
range counts `[5, 8, 10, 10, 10, 9, 9, 9, 9, 4, 10, 4, 9, 5, 5, 9, 9, 9, 9, 9, 10, 10, 9, 9]`;
range addresses are not present in the profiler, so no physical address list is
claimed. The 24 range-selection attempts versus 22 executed draws are consistent
with two preparation retries, not 24 guest draw calls.

Source cause: phase 3 routed `target_versions` through
`DrawBacking::baseline_versions`, which invoked `baseline_preflight`. That is a
byte-read barrier: an in-flight physical alias marks preparation blocked and
returns an error. In the imported faithful LOAD path this query occurred after
`self.mirrors.entry(ctx).take()`, before the mirror was restored. The preparation
retry therefore discarded a perfectly usable imported layout. Normal did not
call this tracking-only preflight and retained the mirror.

Phase 4 makes proof-only queries return `None` for in-flight fragments without
reading payload or marking preparation blocked. The byte oracle still uses
`baseline_preflight` and must join before comparing. The mirror stays cached
through attachment LOAD/version queries; its extraction now occurs just before
heap mutation. Live-dirty/pending/subscription/history safeguards are unchanged.
Imported-layout certification still certifies layout only. Unknown proof tokens
cannot trigger a new import walk by themselves. The regression test exercises
an in-flight physical alias through another context, an unrelated known token,
no host reads/no unwind on a version query, and the continuing byte-read barrier.

**Expected, unmeasured:** warm faithful on should retain its mirror as normal
does: zero missing rebuilds, residency entries/walks, payload refresh and mirror
metadata uploads for unchanged layouts. No phase-4 timing or frame-rate result
is claimed until a matched live rerun establishes it.

### 8.2 Resident r285 is still a P1; current metadata does not identify its wait

An exact-prefix scan (not matching later `ctx=3` text inside another context's
profiler line) finds 5,805 ctx3 draw batches: 2,903 have zero draws, 67 have four,
and 2,835 have five. There are **no ctx3 draw refusal batches**, 2,902 successful
ctx3 flips, and no failed flips. The last 100 five-draw submits average 25,131.16
us execution, 33.75 us mirror refresh, two labels, two target LOADs, no resident
hits, no mirror rebuilds, and no mirror payload/metadata uploads. The five-draw
sequence runs from submit 2 through 5,804. Materializations for `wait_reg_mem`,
`depth_view_change` and `flip_scanout` continue through the end of the log.
The final harvest has no pending GPU granules and reports 10,939,206 cumulative
completed GPU destination granules. No missed/racing diagnostics were emitted,
but on mode has no authoritative byte oracle.

By comparison r286 includes 918 22-draw ctx3 batches, beginning at submit 684;
r284 has 3,505 starting at 1,362 and r283 has 697 starting at 1,156. These are
not matched render workloads. A stale/absent native image cannot by itself explain
missing host draw calls: sampling happens after draw admission. The metadata
therefore establishes continued submit/flip processing and no ordinary per-draw
refusals. It does **not** prove guest observation of each completion or identify
a guest loading-thread wait, a missed completion outside
this log, or an earlier visual/state problem. No retail kernel, guest RAM,
command dump or frame bytes were read to infer a cause. Do not claim that the
mountain was fixed or that 15 fps is a title-screen speedup.

Phase 4 adds `phase=submit_progress` under `OPGPU_PROFILE_SYNC=1`: decoder packet,
executed/skipped draw, skipped dispatch, label, barrier and fault counts,
SubmitComplete presence and the last label's address/value/width/interrupt
metadata. Flip-label release/skip counters now print with that same profiling
switch. These separate missing command work, renderer refusals and missing guest
completion on the next run. They do not change guest behavior. The existing
backend log lacks the guest wait state needed to finish root-cause analysis;
an existing grep-only guest progress log was requested from the supervisor.
This P1 remains open, with no speculative resident-policy change.

### 8.3 Review3 P2 fixes and qualification

Legacy paired PING/SUM/v1/error/replay replies now use `GuestRam::write`, including
its before/after physical version accounting under the ledger mutex. An isolated
subprocess test subscribes a cached reply granule, leaves the request and unrelated
cache on separate granules, and sends PONG, malformed-version ERROR and unknown-
message ERROR replies. Each reply advances only the destination token, without
relying on a used-ring store.

QEMU ordinary bulk address-space writes, physical scalar templates (including
cached variants) and ROM/RAM-loading writes acquire the existing physical writer
lease before the first store. They retain it through ordinary dirty notification
and mark/retire it afterward. A writer outside BQL that is descheduled after the
visible store remains live-dirty at every intervening harvest; a writer that
retires before the harvest's lease scan still leaves its final dirty mark. No
writer mutex is held across mutation or through backend/GPU work. Pointer map/
cache leases and the external-device gate remain in place. The host model now
compiles the actual patched bulk/scalar mutation bodies and injects harvest
immediately after their store, before notification; both remain dirty and then
become known only after lease retirement and a later harvest. ROM bracketing is
also checked against the actual source. Both review3 findings are addressed in
code rather than declared unreachable.

Host validation and refreshed binary identities are recorded in
`/private/tmp/s34/handoff4.md`. Actual HVF/vCPU and GPU differential qualification,
matched live mirror cost, and especially the resident wrong-frame P1 remain
supervisor work. Do not close the spike or treat the prototype as correctness-
qualified from these host tests alone.

## 9. Phase 5: retry upload certificates, unharvested aggregate proofs, progress metadata

2026-11-14. Review4 identified two independent stale-reuse defects. Neither is
qualified by the existing byte oracle: one concerns device upload ownership,
and the other allows an aggregate proof to bypass a copied page's unknown token.

The draw path now couples shader mirror refresh to device freshness. A nonempty
refresh, or a refresh error, revokes that context's uploaded heap certificate
before any subsequent fallible preparation. If an attachment LOAD, dependency
join, or recursive capability fallback abandons the local upload ranges, the
retry retains the coherent host mirror and imports but must upload it in full.
Clean refreshes preserve the certificate and the phase-4 imported-layout fast
path. The host regression changes copied vertex bytes, drops the first attempt's
upload list, calls the ordinary failed-preparation cleanup, then refreshes again
with the same heap generation. A host byte array represents device storage;
the final device bytes must equal the mirror for tracking both off and on.

The physical ledger maintains a count of unharvested subscriptions. Aggregate
revision and history queries return unknown while that count is nonzero, with
constant-time gating rather than a page scan on every query. Disjoint harvested
range proofs still work. Every host write to a subscribed page advances the
clock and change history, including pages with unknown versions; such writes
leave the page unknown until CPU harvest. Tests cover a warmed ledger, a new
post-ingress subscription, CP-style writes to it, independent known ranges,
history recovery after harvest, duplicate subscriptions and invalidation.

The QEMU patch generator includes `system/memory_ldst.c.inc`. Sorted file order
and system diff's blank-line placement reproduce the existing patch byte for
byte (SHA-256 `b6fce3401fdac4f9d854c604a54df3d94edfd19fa9bad06a4482a07993f632cd`).
The host generator regression uses temporary synthetic trees and requires both
scalar writer lease edges in the emitted patch. No QEMU code or private bitmap
ABI changes in phase 5; rebuilding the identical isolated binary is unnecessary.

Under `OPGPU_PROFILE_SYNC=1`, the backend additionally emits execution metadata:

- `phase=guest_progress`: context, submit, packet VA and elapsed submit time;
  label begin/published address/value/width/interrupt, EOP selector/address,
  and WAIT_REG_MEM begin/polled address/reference/mask/comparison/poll-count/result.
  Begin precedes queue joins. No additional backing reads or command capture.
- `phase=flip_progress`: preparation/deadline, planned release addresses,
  individual release success and final completion. Asynchronous `flip-label`
  counters now honor profile mode too.
- `phase=tracking_clean`: skipped retained-attachment comparisons, colour/depth
  reload checks, and imported/copied texture conversions, with context/source
  address/size and proof type where relevant.
- `phase=sampled_image_reuse`: immutable image ID/allocation/source, readiness,
  and whether Vulkan actually skips conversion. Runtime texture proof lines
  carry the same image ID, so an ID hit still awaiting upload is distinguishable
  from reuse of a ready conversion.
- `phase=resident_materialization`: begin and completion for each native version.

The execution host regression compares profiling off and on across successful
and exhausted WAIT_REG_MEM polls. It requires identical results, completion
events and backing-read counts, plus ordered progress records and no EOP after
a failed wait. Existing submit_progress counters distinguish executed draws
from refused/skipped packets. These observations concern backend execution and
publication; they cannot prove guest CPU observation or a guest loading state.
The resident r285 wrong-frame P1 remains open pending the next matched live run;
no source evidence yet justifies a speculative image or materialization fix.

Phase-5 validation completed: transport 40 passed/1 ignored, runtime 325/18,
execution integration 50/10, resident on/check 11 each, standalone ledger 5;
QEMU host models and authored synthetic replay passed. The saved pre-fix runtime
regression failed on lost device vertex uploads with tracking off; the transport
regression returned Some(2) instead of unknown for a new subscription. Fixed
worktree tests passed after cleaning copied-tree root-package artifacts from the
shared target directory. Refreshed backend SHA-256:
`d96c6bb52b9178133f4cffc7e97ad675700ffada963409caf983726d6a299047`.
QEMU patch/binary are unchanged. Cargo gate checks, serial background policy,
syntax, whitespace, patch equality/apply and QEMU signature checks passed.
No live/GPU frame qualification here. Bead append failed with workspace gate and
authoritative Dolt LOCK operation-not-permitted errors; intended append and exact
error are `/private/tmp/s34/phase5-bead-note.txt` and `phase5-bead.log`.
