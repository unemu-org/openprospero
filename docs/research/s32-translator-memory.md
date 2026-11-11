# S32: translator memory and code coherence on arm64

2026-11-10, op-xe1.26.28 (memory), op-xe1.26.29 (speed), op-xe1.26.5.8 (G8 code
invalidation). Spike branch `spike/s32-arm64`; commits `2d2862b4` (memory reports),
`5fa72cee` (x86jit `bf4c8f6`), `7562a229`..`15834c3d` (range invalidation, direct-memory
aliases, loader records). All numbers are from S24 dev sessions on the Mac under HVF: SysCore
to the ShellUI home menu, then Celeste (CUSA11302, the owner's own dump) at its title, with a
DTrace observer collecting `XI_REPORT_MEM` records for 540-720 s. Evidence is private under
`/Volumes/Dane/orbkit-dev/private/s32/m9a-dev-0*`.

## Measuring

x86jit `bfc6930` added `Vm::memory_stats()` (xj-2jb.6). Translated processes now send it as
`XI_REPORT_MEM` (kind 59): one REPORT per field, `a` = field id, `b` = value, `c` = lifetime
token << 32 | sequence, at most every 10 s from the syscall path and once at exit
(`runtime/orbis-xlate/xlate/src/memory_report.rs`). Field ids 1-19 are the x86jit snapshot,
20-29 its cache and background-compiler counters (pin `bf4c8f6`), 30-32 the translator's full
and range invalidations, 33-47 the reasons for full invalidations, 48-59 their sub-reasons
(`kernel/sys/compat/sce/sce_xi.h`). `tests/orbis/memory_xlate.py` turns them into
`memory-xlate.json`. Dev sessions collect no XI trace, so runs use a deploy observer that
prints the records.

## What the memory was

| Step | Code-map metadata | Compiled code | Live compiled units |
| --- | --- | --- | --- |
| x86jit `bfc6930`, full invalidation | 8.9 GiB | 3.7 GiB | 2.62M |
| x86jit `bf4c8f6` (xj-2jb.7, xj-2jb.8) | 2.7 GiB | 4.0 GiB | 2.82M |
| range invalidation, before review fixes | 0.58 GiB | 1.2 GiB | 0.68M |
| review-fixed rules (shared or unknown backing flushes fully) | 1.4 GiB | 2.0 GiB | 1.39M |
| direct-memory aliases, precise release, loader records | 0.77 GiB | 1.14 GiB | 0.81M |

Totals are per-field maxima summed over about 100 translated processes; categories do not sum
to RSS.

Two faults explained most of it:

1. **x86jit kept fault metadata for every unit forever** (about 3.7 KB per unit). Fixed in
   x86jit `febb22f` (xj-2jb.7): about 0.9 KB per live unit on this workload.
2. **The translator dropped the whole code cache after every mapping-class syscall.**
   `local_coherence()` invalidated 0..2^64 after each mmap, munmap, mprotect, madvise,
   mtypeprotect, batch map and dynlib call. ShellUI made 2,531 such calls in 12 minutes and
   dropped 12.4M blocks; audiod published 358,694 background units for 1,400 compiled
   entries. Every dropped block went back through the interpreter and the background compiler,
   and every published unit stayed allocated.

## Range invalidation and its rules

`runtime/orbis-xlate/xlate/src/coherence.rs` derives the affected guest ranges from the
syscall arguments and the kernel completion and calls x86jit's range API. The backend's global
link clear runs only when a range dropped a unit. Four fresh reviews closed these cases:

- **Aliases.** A write through one view of a backing object can change code compiled from
  another view. The translator keeps a provenance map per guest interval: private, shared,
  unknown, a known direct-memory token (628 `mmap_dmem`; 477 with the held-file dmem check
  flag; the token is argument 5) or a possible dmem fd offset. A change to direct memory
  invalidates every VA range that maps the same token bytes. A change to unidentified shared
  backing invalidates fully. Kernel-created startup mappings are private.
- **Direct-memory release** (ioctl 54, release and checked release) invalidates the aliases of
  the released bytes. The translator forwards its own copy of the 16-byte input, so the kernel
  consumes exactly the recorded range. Only intervals that can alias direct memory block
  precision.
- **Dynlib loads and unloads (594/595)** read a loader completion record (XI CTL 17, sequence
  in `xc_aux[0]`). The kernel records the new or removed image reservations, the patched
  import slots and GOT words, the resolver/thunk pages and the handle copyout before each
  write. A complete record, also on errors, gives ranges; restarts, overflow, mismatches and
  missing records flush fully. 599 always flushes fully.
- Full fallbacks stay for batch map 548 (entries are copied one by one and can remap the
  array), truncation (479, 480, `O_TRUNC` opens and `shm_open`), `setrlimit(RLIMIT_STACK)`,
  MAP_FIXED over shared or unknown backing, bad arguments and partial failures. A syscall that
  returns `XI_RET_RESTART` counts as incomplete.

Result on the Celeste title: 9 full vs 567 range invalidations for Celeste, 75,877 live units
(was 594k). The remaining full fallbacks are ShellUI's dynlib loads whose records touch shared
or unknown memory (306), audiod's shared fd mappings (97) and ShellCore's `O_TRUNC` opens (40).

## Host memory

The S24 harness maps guest RAM for the GPU backend. It used a 32 GiB shared file on the private
USB volume. macOS wrote dirty guest pages back to that file, and the Mac panicked twice in the
storage stack (2026-11-02, 2026-11-10). On macOS the harness now uses `memory-backend-shm`
(chapter 09, S09), `OP_OPGPU_RAM=file` keeps the old mode. With shm, every guest page touched is
host memory, so a 32 GiB guest pushed macOS into memory pressure. After the fixes above, a
16 GiB guest runs ShellUI and Celeste; QEMU's RSS peaks at 10-11.5 GiB. The target is native
size (8 GiB on amd64).

2026-11-11, integration `e349390b` (x86jit `73ed5d6`): an **8 GiB guest**, the native size, boots
to ShellUI and runs the Celeste title for 540 s (`m9a-int8g-r29`). QEMU's RSS stays at 8.8 GiB,
the host keeps 73 % free memory, and the title runs at 1.57 fps, the same as with 12 GiB
(`m9a-pin73-r28`, 1.53 fps). Translator memory at the last samples, summed over 105 processes:
0.74 GiB code-map metadata, 0.66 GiB compiled code, 0.32 GiB interpreter IR.

**Addendum 2026-11-11 (later the same day): 8 GiB is not enough for every run.** In 3 of 8 Celeste
runs with an 8 GiB guest, the guest kernel killed Celeste and ShellUI with "failed to reclaim
memory": `m9a-abb-b2-r46` and `m9a-abb-pool2-r48` (x86jit `00400e9`, the second after 7
minutes) and `m9a-pin979-r50` (x86jit `979ba53`, after 2.5 minutes). The other five runs were
clean for 540 s. Both opgpu backends and both x86jit pins are affected, so neither is the
cause. The single clean run above was not enough evidence. The S32 runner default returns to
16 GiB; what fills guest RAM at 8 GiB is op-xe1.26.34.

## Speed

Boot to the home menu fell from 215-275 s to 103-155 s. Celeste's title frame rate stays
between 1.5 and 2.1 fps: the frame is bound by the single GPU backend worker (op-1y2.5,
op-1y2.14), not by translation. x86jit `xj-2jb.9` will stop Celeste's 75k-130k failed
background compiles of blocks with more than 249 memory accesses.

## Open

- ShellUI dynlib records over shared or unknown memory; audiod shared fd mappings; `O_TRUNC`
  opens (op-xe1.26.28).
- x86jit phase 2 (dense code memory) and phase 3 (reclaiming dropped code and metadata).
- Cross-process code coherence and already-executing translated instructions remain out of
  scope, as before.
