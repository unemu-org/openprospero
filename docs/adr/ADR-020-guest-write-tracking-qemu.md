# ADR-020 — Guest write tracking through a carried QEMU HVF patch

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
