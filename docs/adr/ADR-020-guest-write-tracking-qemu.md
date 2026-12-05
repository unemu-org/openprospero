# ADR-020 — Guest write tracking through carried QEMU CPU-source patches

Status: accepted 2026-11-14. Owner decision on carrying the QEMU patch: "Zgadzam się, potem i tak
będziemy robić swoje qemu - ale dopiero po 60 fps" (2026-11-14). The spike behind it is S34
(`op-1y2.3`, `docs/research/s34-write-tracking.md`).

## Context

- **The cost of not knowing.** The faithful GPU backend cannot prove that guest memory is
  unchanged between two submits: guest CPU stores to imported RAM are invisible to it. It
  therefore re-uploads textures whose content may have changed (16 version misses per Celeste
  title submit, ~7.9 ms of GPU time per frame), reloads attachments it has just published
  (`reloads_same_surface=6`), and refreshes the mirror. Celeste's title frame is GPU-bound after
  the CPU-preparation caches (ece77c48); 30 fps needs the whole frame under 33.3 ms (frames are
  paced to 60 Hz vblanks).
- **What failed.** A CPU byte comparison of texture snapshots costs ~10 ms of CPU per submit, more
  than the GPU work it saves (op-1y2.15.27, MEASURED). Reload elision without a write proof never
  fires (op-1y2.15.22, `reload_rejected=no_serialized_writes`, MEASURED).
- **What the guest kernel cannot do.** FreeBSD arm64 keeps software dirty bits (`ATTR_SW_DBM`)
  only for managed mappings; GPU direct memory is unmanaged `OBJT_PHYS`, and scanning one pmap
  misses aliases and direct-map writers (READ, S34 section 2-3).
- **What QEMU already has.** The pinned QEMU 11.1.2 implements software dirty logging for HVF with
  `hv_vm_protect` and first-write exits; HVF has no native dirty bitmap (READ, S34 section 3).

## Decision

1. **We carry a patch to the pinned QEMU.** It adds a private dirty tracker over guest-physical
   ranges that the GPU backend subscribes to (16 KiB HVF protection granules on the Mac). Today the
   patch is `tests/experiments/s34/qemu-s34.patch` with an isolated build script; the
   implementation task decides where the production patch lives and how the harness builds it.
   This ADR is the owner-approved hook for that QEMU patch. A full own QEMU fork is deferred until
   the 60 fps goal is reached.
2. **Semantics: the console's, not stronger.** Every guest store that happens before a submit in
   the guest's own order (program order or synchronization before the submit request) is visible
   to that submit. A store that races with the GPU's execution of the submit may be seen or missed
   by it, as on a console where a CPU writes memory the GPU is reading; it must invalidate the next
   submit's cached copy. Guest CPUs are not held across backend preparation or GPU execution.
3. **Harvest at submit ingress, protect before clear.** When a submit first consults the ledger,
   QEMU write-protects the subscribed granules that need re-arming and only then reads and clears
   their dirty bits; a store after the protection faults and re-dirties the granule. Guest CPUs
   rendezvous only while dirty or new granules are re-armed and resume before the reply.
4. **Two gates keep the proof sound.** One protection arbiter in QEMU: no other dirty-logging client
   may restore write permission on a granule the tracker owns. Guest RAM topology must be
   injective (no second guest-physical mapping of the same bytes); otherwise tracking reports
   unknown. Device and DMA writers in QEMU hold leases across their store and its accounting.
5. **Backend version ledger, unknown means faithful.** The backend keeps per-granule versions fed
   by harvests and by its own writes (publication, CP stores, readbacks) at the point they become
   visible. A cached copy (texture image, retained attachment, mirror range) is reused only if no
   covered granule changed since the copy was taken; any unknown state takes the existing faithful
   path. Tracking stays opt-in until the implementation task qualifies it, with a check mode that
   keeps the byte comparison as the oracle and reports any missed write.
6. **Transport.** QEMU and the backend share a bitmap file and a doorbell socket; the guest
   protocol (SPEC.md v1 `DIRTY`) is unchanged.

## Consequences

- MEASURED on the Mac (S34 phase 4, Celeste title screen, back to back, faithful mode): with
  tracking on the title submit takes 29.7-30.2 ms instead of 34.3 ms, texture re-uploads drop from
  60k to 12k per run, a harvest costs ~0.15 ms, and no missed write appeared in ~36k harvests in
  check and on modes. fps stays at ~20.5 because the frame is still above 33.3 ms.
- The S34 prototype stays on `spike/s34-write-tracking`. Its open review findings (a full mirror
  upload after every nonempty refresh, the resident-mode wrong frame) go to the implementation task,
  which is written as target code with review.
- Every QEMU update now has to carry and re-qualify the patch.
- Resident mode (ADR-019 decision 4) may become viable with tracking; that is measured separately.

## Amendments

**Amendment 2026-12-05 (op-1y2.25):** the same physical write ledger
and private subscription/result/live-dirty transport serve native x86_64/KVM
and ARM/HVF. The carried production candidate is
`tools/qemu/patches/linux/opgpu-write-tracker.patch`, against `QEMU_KVM_TAG`
v11.1.4. It extracts the S34 transport, RAM identity validation, software/DMA
leases and HVF arbiter into common system code and adds the KVM CPU source.
The old experimental patch is not applied on top. The Mac production builder
and pin remain unchanged pending a separate rebase/build qualification.

KVM uses bitmap logging. QEMU retains `KVM_MEM_LOG_DIRTY_PAGES` at slot level
independently of ordinary migration/VGA dirty masks; no migration bit is
borrowed. Every slot GET feeds the private accumulator and ordinary dirty maps
before another client can consume/overwrite it. Every manual CLEAR preserves
captured evidence for both consumers. A harvest GETs only subscribed slots and
re-protects only subscribed pages. It runs without stopping vCPUs only when the
host KVM is known not to buffer dirty records per vCPU: an Intel host with
`kvm_intel pml=N`, or an AMD host with `kvm_amd pml=N` or whose CPUID
0x8000000A ECX bit 4 (SVM PML, Zen 6 and later) is clear. Otherwise, or if
detection fails, every harvest runs inside a vCPU rendezvous; CPUs resume before
replying and before GPU preparation. Freshness follows the GPU/CPU synchronization model: a guest CPU write is ordered
before a GPU read only by a later guest submission or by a GPU wait on
CPU-dependent memory (WAIT_REG_MEM and other memory-dependent waits, including
waits that inherit CPU writes through another queue). The tracker therefore
collects at the first generation query after each submission (one serial shared
by all threads and contexts) and after each completed memory-dependent wait;
other queries in the same submit reuse that harvest. Unordered CPU writes
concurrent with GPU execution are data races; check mode reports them. GPU
write leases only mark destination ownership as pending-unknown.
Dirty rings, guest_memfd and unsupported writers fail qualification.

The shared ABI reports the actual host page granule (4 KiB on BC-250; 16 KiB
on Mac HVF), revision, capacity, epoch, status and inspectable physical RAM file
identities. A newly subscribed page stays unknown until a successful harvest.
The backend cross-checks its file-byte table with QEMU's physical topology.
Physical aliases (multiple GPAs for the same host/file bytes) are rejected;
guest virtual aliases of one GPA share a token. The bounded aperture is
2^22 granules (16 GiB on a 4 KiB host), with at most 64 QEMU RAM topology rows.
All complete RAM sections must fit/aligned, even if not yet subscribed.

QEMU host mutation and pointer/cache leases cover the full mutation interval,
including writes before ordinary dirty notification. Active leases re-dirty at
every harvest. Backend host writes account before/after under the ledger mutex;
direct GPU publication leases survive recording/submission through observed
completion, and completion advances tokens before removing ownership or
publishing guest release labels. An abandoned completion keeps ranges unknown.
All tokens share one monotone clock; bounded change history cannot hide a write
to an older page behind an unrelated newer page's version.

Disconnect, backend RAM-table replacement/reset, post-harvest QEMU RAM changes,
device realize/unrealize, VM stop/reset, malformed/stale replies and failed
harvests revoke proofs. A failed session cannot reconnect into its old tokens:
restart both processes with fresh tracker files. Unsupported external mappings
are refused, including non-opgpu vhost, VFIO, ivshmem, balloon/memory devices,
TAP, and uninspectable RAM. No unaccounted external process may map RAM writable.

`OPGPU_WRITE_TRACKING=off` remains the default. `check` compares candidate
same-token ranges with exact current bytes, reports discrepancies, disables
imported reads, and returns unknown to cache consumers so byte refresh remains
authoritative. `on` uses qualified generations without freshness byte scans.
Stock QEMU, absent/incompatible transport and unknown coverage keep returning
None. Check is a diagnostic implementation, not a performance comparison arm.
KVM's live CPU dirtiness is visible only after collection: an observed live byte
difference can be an allowed concurrent CPU race. Require zero diagnostics in
synchronized tests and investigate any live difference; do not silently waive it.

Qualified on the BC-250 (q35, KVM, Celeste) on 2026-12-05: check mode with zero
missed writes, racing differences and faults; fresh-VM A/B with the tracker
on 24.4 fps (median frame 38.6 ms) against off 18.5 fps (52.0 ms), backend
execute 28.2 against 41.6 ms per frame, tracker cost 1.3 ms per frame, about one
harvest per frame. Host/model tests cover synchronized
first writes and re-arm, aliases, multiple vCPUs, independent dirty clients,
DMA/cache leases, CPU/GPU backend stores, faults, remaps and reset/reconnect.
ADR-019 publication, labels, completion, permissions and mode policy are unchanged. Owner approval of this text: 2026-12-05.
